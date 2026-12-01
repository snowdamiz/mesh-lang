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
| libfuzzer-sys (fuzz tests only) | 0.4.13 | (MIT OR Apache-2.0) AND NCSA (review bundled libFuzzer notices as well) | https://github.com/rust-fuzz/libfuzzer |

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
