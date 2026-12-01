# Contributing to Mesh

Start with the behavior you want to change. For a bug, a small Mesh program,
its actual output, and the output you expected give reviewers a reproducible case.
Search existing issues first. Discuss larger changes to the language, runtime,
or public APIs in an issue before writing the implementation.
See [Support](SUPPORT.md) for issue forms, [Security](SECURITY.md) for private
reports, and the [Code of Conduct](CODE_OF_CONDUCT.md) for community standards.

## Development setup

For compiler work, install Git, stable Rust, LLVM 21.1, and a C compiler and
linker. Set `LLVM_SYS_211_PREFIX` to your LLVM installation. On macOS with
Homebrew, use `export LLVM_SYS_211_PREFIX="$(brew --prefix llvm@21)"`.
The [compatibility workflow](.github/workflows/compatibility-matrix.yml)
has setup commands for Linux, Windows, and macOS.

```sh
cargo build --workspace --locked
./target/debug/meshc --version
```

Use the compiler from this checkout to run your examples. An installed
`meshc` on your PATH may be a different version. To enable the pre-commit
hook, run `bash scripts/install-git-hooks.sh` once from the primary clone.
It rejects filesystem sidecar files and fixes staged trailing whitespace
where safe.

## Working with a coding agent

Give the agent the reproducer or desired behavior, the relevant files, and a
command that demonstrates success. If several agents work in parallel, give
each a distinct task and verify their combined diff. Point the agent to [AGENTS.md](AGENTS.md) for
repository rules. When editing Mesh programs, `meshc guide` serves the
compiler’s bundled language guide. `meshc skills setup` can install the same
guidance for your coding tool. [Setup and supported tools](https://meshlang.dev/docs/tooling/#read-the-offline-guide-and-install-the-mesh-skill)

You own the patch you submit, including generated code and tests. Read the
diff and check new API names and examples against the implementation. For a
bug fix, try the reproducer before and after the change. For example, if a
change fixes an incorrect diagnostic, run the same `.mpl` file through both
compilers and compare the output. If the patch also changes a test expectation
or a `.law` file, check the new expectation against the original requirement.
Keep private reports, credentials, and local `.env` values out of prompts,
test fixtures, logs, and pull requests.

## Common commands

Run the checks for the area you changed. The
[authoritative verification workflow](.github/workflows/authoritative-verification.yml)
defines the checker-free workspace and native verification tests, separate
pinned Z3 and Lean reference lanes, and integration checks.

| Change | Run from the repository root |
| --- | --- |
| Rust code | `cargo fmt --all -- --check`, then the affected crate’s tests, for example `cargo test --locked -p mesh-parser` |
| Native laws and proofs | `cargo test --locked -p meshc --test e2e_native_verification -- --test-threads=2` (no external checkers) |
| Reference law/proof compatibility | Configure `MESH_VERIFY_Z3` and `MESH_VERIFY_LEAN` as in the reference lane, then run `cargo test --locked -p meshc --test e2e_laws -- --test-threads=2` |
| Language docs and examples | `cargo test --locked -p mesh-lint --test website_examples` and `cargo test --locked -p mesh-fmt --test corpus` |
| Docs website | `npm --prefix website ci` then `npm --prefix website run build` |
| Package website | `npm --prefix packages-website ci`, `npm --prefix packages-website test`, then `npm --prefix packages-website run build` |

For both sites, use Node.js 22.12 or later in the 22.x series with npm.
Use `npm --prefix website run dev` and `npm --prefix packages-website run dev`
to preview them on ports 5173 and 5174. Override their cross-site links with
`VITE_PACKAGES_URL` and `VITE_SITE_URL`, respectively.

### GitHub Actions

Pull requests and pushes to `main` run the authoritative verification,
cross-platform compatibility, and performance smoke checks for the affected
parts of the repository. New commits cancel superseded pull request and main
runs of those workflows. Manual dispatches and nightly runs are independent.
Release and deployment workflows retain their own concurrency policies.

| Compiler change | Pull request verification |
| --- | --- |
| Only formatter, linter or LSP source/tests | Tooling crates and their package dependents, CLI tooling/format/LSP integration tests, and lint/format checks |
| Lexer, parser or type checker source/tests | Workspace, compiler integration and proofs, Linux PostgreSQL 17.11, and performance smoke |
| Other compiler inputs, build configuration, scripts or unknown paths | Full verification, including all six release-build targets and all six PostgreSQL version/OS combinations |

Mixed compiler changes do not qualify for the focused tooling shard. The
shard checks the Cargo dependency graph and fails if a new dependent crate
is not covered. Compiler changes
on `main` and manual dispatches retain full verification. The grouped
PostgreSQL jobs build versions 17.11, 18.7 and 19.0 on Linux and macOS.
Version 17.11 also runs version-independent unit tests; later versions run
the live tests and effect fence. Each version has separate proof artifacts.
The pinned Mesh/Oban baseline runs nightly on Linux with PostgreSQL 17.11,
on manual dispatch, and when its harness inputs change.

The [release asset workflow](.github/workflows/release.yml) builds and tests
the installers when their inputs change on `main`, weekly, and on release
tags. To check the installers before merging a change, run the workflow
against your branch with `installer_verification_only` enabled. Tagged
releases still require the full release proof.

Authoritative CI uses line-table debug information for dev and test builds.
This keeps source locations in backtraces without full variable debug data.
Release builds are unchanged.

The [build cache experiment](.github/workflows/build-cache-experiment.yml)
is manual only. It compares the existing Cargo caching policy with a
1 GiB sccache trial, using the same compiler build. Cache writes are off
by default. To test warm restores, enable trial cache writes on main,
then rerun at the same revision and at a changed revision.

The public repository uses standard GitHub-hosted runners. Shared compiler
and LLVM caches are populated by main-branch CI. Pull requests restore those
caches without saving separate copies for each PR.

## Pull request guidelines

Explain what changes for a user, link the related issue if there is one, and
include the exact commands you ran with their results. Flag any check you
couldn’t run and why. If an agent drafted a fix or a test, tell reviewers
about assumptions or parts that still need independent verification. A
short example or before-and-after result is more useful than a chat transcript.

Update affected examples, starter templates, and docs in the same PR as a
public behavior change. Call out breaking changes and migration steps in the
[pull request template](.github/pull_request_template.md). Contributions are
licensed under the [project license](LICENSE).

## Releasing

Maintainers can run `git push origin main:release` from an up-to-date local
`main`, or manually run the [Release workflow](.github/workflows/release-branch.yml).
The push defaults to a patch bump. Put `[minor]` or `[major]` in the pushed
commit’s subject for a larger bump, or choose the bump in the manual workflow.
The workflow tags the version and dispatches binary publication and site
deployments. It also tries to fast-forward `main` to the release commit. If
`main` advanced meanwhile, merge the release commit back into `main`.
The [VS Code extension](.github/workflows/publish-extension.yml) publishes separately.

### Historical release verification

The [release assembly verifier](scripts/verify-m034-s05.sh) checks a specific
tag-push workflow and publishes a proof package to the live registry. Its
remote evidence check expects GitHub `push` events. A successful manual
dispatch can therefore fail this check. Maintainers reproducing that workflow
with the required credentials can run it from the repository root.

```bash
set -a && source .env && set +a && bash scripts/verify-m034-s05.sh
```

The verifier derives `v<Cargo version>` and `ext-v<extension version>` from
the manifests. It checks `deploy.yml`, `deploy-services.yml`,
`authoritative-verification.yml`, `release.yml`, `extension-release-proof.yml`,
and `publish-extension.yml`. It records the selected tags in
`.tmp/m034-s05/verify/candidate-tags.json` and the matched workflow runs in
`.tmp/m034-s05/verify/remote-runs.json`.

The public checks cover the [shell](https://meshlang.dev/install.sh) and
[PowerShell](https://meshlang.dev/install.ps1) installers, [Getting Started](https://meshlang.dev/docs/getting-started/),
[Developer Tools](https://meshlang.dev/docs/tooling/), and the proof package’s
[detail page](https://packages.meshlang.dev/packages/snowdamiz/mesh-registry-proof),
[search result](https://packages.meshlang.dev/search?q=snowdamiz%2Fmesh-registry-proof),
and [registry API result](https://api.packages.meshlang.dev/api/v1/packages?search=snowdamiz%2Fmesh-registry-proof).
