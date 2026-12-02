# Third-party components

The Mesh package source is MIT-licensed under the repository's LICENSE.
It links unmodified public Tree-sitter runtime and grammar crates (including
their generated C parsers and external scanners) via Cargo. No grammar
source is copied into this repository.

These are the direct dependencies selected for source qualification. The
license identifiers below describe the expected upstream licensing, not an
audit of a resolved archive. Use the license files and copyright notices
from the **exact resolved crate releases**, not a copy from their main
branches.

| Component | Version | Expected license | Upstream |
| --- | --- | --- | --- |
| tree-sitter | 0.26.13 | MIT | https://github.com/tree-sitter/tree-sitter |
| tree-sitter-javascript | 0.25.0 | MIT | https://github.com/tree-sitter/tree-sitter-javascript |
| tree-sitter-typescript (TypeScript and TSX) | 0.23.2 | MIT | https://github.com/tree-sitter/tree-sitter-typescript |
| tree-sitter-swift | 0.7.3 | MIT | https://github.com/alex-pinkus/tree-sitter-swift |
| serde | 1.0.228 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json | 1.0.149 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| libfuzzer-sys (fuzz tests only) | 0.4.13 | (MIT OR Apache-2.0) AND NCSA (crate declaration; see bundled source below) | https://github.com/rust-fuzz/libfuzzer |

Before publishing a built native archive, generate a complete license
inventory from the locked production dependency graph, review the grammar
license files and the transitive dependencies (including any separately
licensed generated/scanner sources), and attach the full required original
copyright/license texts to the distribution. Do the same separately for
the development/fuzz distribution. Include the Mesh MIT notice. A Cargo
license field is not a substitute for preserving copyright notices.

The hosted qualification commands in README.md produce locked dependency
inventories for both graphs. The maintainer must complete the inventory
and retain the actual license files before release. No third-party license
text is invented here in place of the authoritative releases.

### Exact TypeScript grammar source notice

The published `tree-sitter-typescript 0.23.2` crate declares MIT but its
archive does not include the license file. The checked-in supplemental
notice in `notices/tree-sitter-typescript-0.23.2/` is verbatim upstream
`LICENSE` at source commit
[`f975a621f4e7f532fe322e13c4f79495e0a7b2e7`](https://github.com/tree-sitter/tree-sitter-typescript/blob/f975a621f4e7f532fe322e13c4f79495e0a7b2e7/LICENSE),
matching the published crate’s `.cargo_vcs_info.json` and both committed
lockfile checksums. The collector verifies the release identity and
exact supplemental bytes before copying this notice. Other missing
notices still fail; this is not an advisory or license-policy exception.
Manual license review remains required.

### Exact r-efi packaged notice

The fuzz lock resolves `r-efi 6.0.0` with its declared
`MIT OR Apache-2.0 OR LGPL-2.1-or-later` license expression. The published
archive and [source commit `7e1b0322`](https://github.com/r-efi/r-efi/tree/7e1b0322d31d625f81a5656096330934f9cd835d)
contain the license and attribution in `AUTHORS`, as explicitly
referenced by `README.md`, rather than a file named LICENSE or NOTICE.
The collector recognizes these two exact packaged files for this
specific locked release, verifies the crate checksum, VCS commit and
file hashes, and copies the verbatim bytes and provenance into the
evidence. Arbitrary AUTHORS files do not qualify as licenses. This
retains the published license expression without selecting a license
or waiving manual review.


### Exact libFuzzer source and license evidence

The separate fuzz workspace resolves `libfuzzer-sys 0.4.13`. The
production package lock does not contain this crate. The fuzz lock's
crate checksum is
`a9fd2f41a1cba099f79a0b6b6c35656cf7c03351a7bae8ff0f28f25270f929d2`,
which matches the [published crate archive](https://static.crates.io/crates/libfuzzer-sys/libfuzzer-sys-0.4.13.crate).

The archive's `.cargo_vcs_info.json` identifies rust-fuzz commit
[`719e4efb9b8857ebaa782ae59376c8cbb78fed0f`](https://github.com/rust-fuzz/libfuzzer/tree/719e4efb9b8857ebaa782ae59376c8cbb78fed0f).
Its [Cargo manifest](https://github.com/rust-fuzz/libfuzzer/blob/719e4efb9b8857ebaa782ae59376c8cbb78fed0f/Cargo.toml)
declares `(MIT OR Apache-2.0) AND NCSA`. The exact
[README](https://github.com/rust-fuzz/libfuzzer/blob/719e4efb9b8857ebaa782ae59376c8cbb78fed0f/README.md)
describes NCSA for the bundled directory and MIT or Apache-2.0 for
the wrapper. The crate includes the wrapper's `LICENSE-MIT` and
`LICENSE-APACHE`, but no license file in `libfuzzer/`.

The exact rust-fuzz
[vendoring script](https://github.com/rust-fuzz/libfuzzer/blob/719e4efb9b8857ebaa782ae59376c8cbb78fed0f/update-libfuzzer.sh)
identifies LLVM commit
[`a47b42eb9f9b302167b4fc413e6c92798d65dd0b`](https://github.com/llvm/llvm-project/tree/a47b42eb9f9b302167b4fc413e6c92798d65dd0b/compiler-rt/lib/fuzzer).
All 56 packaged files under `libfuzzer/` match the corresponding Git
blobs at both commits. Of those, 53 C/C++ files and two `.def` files
carry the SPDX header `Apache-2.0 WITH LLVM-exception`. The remaining
file is `README.txt`. These headers and the wrapper declarations are
recorded separately, without resolving their difference.

The checked-in supplement in `notices/libfuzzer-sys-0.4.13/` preserves
the verbatim upstream files:

- LLVM [LICENSE.TXT](https://github.com/llvm/llvm-project/blob/a47b42eb9f9b302167b4fc413e6c92798d65dd0b/LICENSE.TXT).
- Compiler-rt [LICENSE.TXT](https://github.com/llvm/llvm-project/blob/a47b42eb9f9b302167b4fc413e6c92798d65dd0b/compiler-rt/LICENSE.TXT).
- Compiler-rt [CREDITS.TXT](https://github.com/llvm/llvm-project/blob/a47b42eb9f9b302167b4fc413e6c92798d65dd0b/compiler-rt/CREDITS.TXT),
  referenced by the compiler-rt legacy copyright notices.
- The exact rust-fuzz vendoring script, retained as text, not executed.

Both LLVM license files contain the Apache 2.0 terms with the LLVM
exceptions and the respective legacy NCSA terms. Compiler-rt's license
also includes its legacy MIT terms. Preserve the complete files, not
an extracted or substituted SPDX text.

`provenance.json` records the SHA-256 and Git blob SHA-1 of each
supplemental file, the original packaged declarations, and all 56
bundled files. It includes each of the 55 verbatim source license
headers. The collector verifies the locked release identity, the
complete bundled file set, the file hashes, and the supplemental
manifest and license bytes. It copies the wrapper notices, README,
original Cargo manifest, LLVM files, and provenance into the fuzz
notice evidence. The collector fails even if the wrapper's two
license files are present but any required bundled material is absent
or changed. The notice regression check uses both locked Cargo graphs
and verifies deterministic collection and rejection of incomplete
evidence.

### License acceptance remains open

Mesh's existing [dependency policy](../../docs/security/dependency-policy.md)
governs cryptography and secret handling. It requires license review
for that scope, but its reviewed provider table is not a general license
allowlist for optional native packages or test tools. The existing
workspace fuzz lock also contains libfuzzer-sys 0.4.13. That is evidence
of prior use, not an explicit acceptance of NCSA or the LLVM exception
for this package's separate fuzz graph.

The candidate remains held pending explicit maintainer acceptance of
the exact development-only graph and applicable terms, including the
crate's NCSA declaration, the LLVM-exception headers, and the upstream
legacy terms retained above. Neither collecting the notices nor a
clean dependency audit grants that acceptance. The production notice
graph must still pass its own review. No license selection, policy
change, or waiver is made here. Any downstream acceptance requirements
and approval to distribute remain separate.
