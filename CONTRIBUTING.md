# Contributing to Mesh

Thanks for contributing.

This repository contains the Mesh language, compiler/runtime/tooling crates, starter templates, examples, docs, and release verification scripts. Good changes here are usually small, explicit, and backed by the smallest truthful verification command.

## Before you start

- Search existing issues and pull requests first.
- For larger changes, behavior changes, or design changes, open an issue before writing a large PR.
- Keep changes scoped. Separate refactors from behavior changes unless they are inseparable.
- If you change public behavior, update the relevant docs, examples, starter templates, or release surfaces in the same PR.
- Follow the expectations in [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- For security issues, do **not** open a public issue. See [SECURITY.md](SECURITY.md).

## Development setup

### Required

- Rust toolchain
- Git

### Commonly needed

- Node.js and npm for `website/` and `packages-website/`
- Docker for starter, Postgres, and clustered/container verification flows

### Recommended repo hook setup

Install the repo-owned pre-commit hook once per clone:

```bash
bash scripts/install-git-hooks.sh
```

That hook runs `scripts/verify-whitespace.sh --staged --fix` before each commit. It trims safe staged trailing whitespace automatically, then fails closed if whitespace errors remain.

Git cannot force local hooks from a clone, so GitHub enforcement also lives in CI. Pull requests and `main` pushes run the same whitespace guard on the incoming diff.

## Common commands

Use the lightest command that truthfully proves your change.

### Rust workspace

```bash
cargo build
cargo test -p <crate>
```

Examples:

```bash
cargo test -p meshc -- --nocapture
cargo test -p mesh-lsp -- --nocapture
cargo test -p mesh-rt -- --nocapture
```

### Docs site

```bash
npm --prefix website ci
npm --prefix website run build
```

### Packages website

```bash
npm --prefix packages-website ci
npm --prefix packages-website run build
```

To work on both sites together, run `npm --prefix website run dev` (port 5173)
and `npm --prefix packages-website run dev` (port 5174); the dev servers link
to each other. A production build links to meshlang.dev and
packages.meshlang.dev unless you set `VITE_PACKAGES_URL` (docs site) or
`VITE_SITE_URL` (packages website) when you build it, for example to preview
both builds locally.

### Repo-owned verification scripts

This repo also carries many targeted verification rails under `scripts/verify-*.sh` and `scripts/verify-*.ps1`.

If your change touches a retained proof surface, starter template, editor integration, or release workflow, rerun the relevant verifier instead of relying only on broad workspace tests.

## Pull request guidelines

A good PR usually includes:

- a clear summary of what changed and why
- a linked issue when the change is non-trivial
- the exact verification commands that were run
- docs/example/template updates when public behavior changed
- focused diffs without unrelated churn

Use the pull request template and paste the exact commands you ran.

## Code and docs expectations

- Follow the surrounding style of the crate, package, or docs area you are editing.
- Prefer targeted tests over broad incidental rewrites.
- Keep starter and docs workflows honest: do not document a command path that the repo does not actually verify.
- Do not commit secrets, local `.env` files, generated release artifacts, or transient `.tmp/` output.

## Releasing

Everything ships from the `release` branch:

```bash
git push origin main:release
```

That bumps the language version, tags it, builds and publishes the GitHub
release (binaries for every target, plus cryptographic evidence), and deploys
the registry, the packages website and the docs site.

- The version is the newest `vX.Y.Z` tag plus a **patch** bump.
- Put `[minor]` or `[major]` in the **subject line** of the pushed commit to
  bump those instead. The body is ignored on purpose: it is where a commit
  explains itself, so it is where a marker turns up by accident.
- Or run the **Release** workflow from the Actions tab and pick the bump.
- The version bump is committed back to `main`, so the next
  `main:release` push fast-forwards. If `main` moved during a release, the run
  warns and you merge `release` into `main` yourself.

The workflow is `.github/workflows/release-branch.yml`. It pushes with the
built-in `GITHUB_TOKEN`, which starts no workflows, so it dispatches the release
and deploy workflows explicitly rather than relying on the tag push.

On pull requests and pushes to `main`, `compatibility-matrix.yml` builds
`meshc` for each release target and `meshpkg` for all except the musl-only
target.

### Verify a release

Verify a public release from the repository root with `.env` loaded:

```bash
set -a && source .env && set +a && bash scripts/verify-m034-s05.sh
```

Candidate tags:

- Binary release candidate tag: `v<Cargo version>` from `compiler/meshc/Cargo.toml` and `compiler/meshpkg/Cargo.toml`
- VS Code extension release candidate tag: `ext-v<extension version>` from `tools/editors/vscode-mesh/package.json`

Hosted rollout evidence must exist for these exact workflows:

- `deploy.yml`
- `deploy-services.yml`
- `authoritative-verification.yml`
- `release.yml`
- `extension-release-proof.yml`
- `publish-extension.yml`

Public endpoints checked:

- `https://meshlang.dev/install.sh`
- `https://meshlang.dev/install.ps1`
- `https://meshlang.dev/docs/getting-started/`
- `https://meshlang.dev/docs/tooling/`
- `https://packages.meshlang.dev/packages/snowdamiz/mesh-registry-proof`
- `https://packages.meshlang.dev/search?q=snowdamiz%2Fmesh-registry-proof`
- `https://api.packages.meshlang.dev/api/v1/packages?search=snowdamiz%2Fmesh-registry-proof`

Evidence files:

- `.tmp/m034-s05/verify/candidate-tags.json`
- `.tmp/m034-s05/verify/remote-runs.json`

## Where to file what

- Reproducible defects: use the **Bug report** issue form.
- New capabilities or workflow improvements: use the **Feature request** issue form.
- Docs problems: use the **Documentation issue** form.
- Security reports: use the private path described in [SECURITY.md](SECURITY.md).

## License

By contributing, you agree that your contributions will be licensed under the project license in [LICENSE](LICENSE).
