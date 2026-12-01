#!/usr/bin/env bash
# Reads changed paths on stdin and prints which CI areas they touch, as
# `area=true|false` lines for $GITHUB_OUTPUT. `--all` requests full verification and deploy areas.
#
#   compiler       the compiler, runtime and tooling suites and the release
#                  builds; also every path not classified below, so a new
#                  directory is tested until someone says otherwise
#   docs_site      the docs site (website/), deployed to GitHub Pages
#   packages_site  the packages website, deployed to Cloudflare
#   registry       the registry service, deployed to Cloudflare
#   editors        the VS Code extension and the Neovim syntax
#
#   tooling_only   compiler inputs only affect the formatter, linter or LSP
#   deep           a compiler input outside the narrow source/test classes
#   parity_baseline the pinned Jobs baseline harness or CI configuration
#
#   git diff --name-only --no-renames -z <base> HEAD | scripts/ci-changed-areas.sh --null
set -euo pipefail

compiler=false docs_site=false packages_site=false registry=false editors=false
tooling_only=false deep=false parity_baseline=false
non_tooling=false
all() {
  compiler=true docs_site=true packages_site=true registry=true editors=true
  non_tooling=true deep=true parity_baseline=true
}

if [[ "${1:-}" == --all ]]; then
  all
else
  delimiter=$'\n'
  case "${1:-}" in
    --null) delimiter='' ;;
    '') ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  while IFS= read -r -d "$delimiter" path || [[ -n "$path" ]]; do
    # Baseline inputs overlap compiler and CI areas. Keep this independent of deploy routing.
    case "$path" in
      scripts/jobs-parity* | scripts/fixtures/jobs-parity* | scripts/lib/jobs_parity* | \
      scripts/tests/*jobs_parity* | scripts/tests/*jobs-parity* | tests/e2e/durable_jobs/.parity | \
      tests/e2e/durable_jobs/.parity/* | tools/performance/versions.env | \
      scripts/ci-x86_64-linux-gnu-clang | .cargo/* | .github/workflows/*)
        parity_baseline=true ;;
    esac

    case "$path" in
      .github/ISSUE_TEMPLATE/* | .github/CODEOWNERS | .github/pull_request_template.md | .github/dependabot.yml) ;;
      # CI itself: run everything once, so the change is exercised.
      .github/* | scripts/ci-changed-areas.sh) all ;;
      # The docs site serves the installers; the release smoke tests them.
      website/docs/public/install.*) docs_site=true compiler=true deep=true non_tooling=true ;;
      # The extension's packaging check reads the tooling page.
      website/docs/docs/tooling/*) docs_site=true editors=true ;;
      website/*) docs_site=true ;;
      packages-website/*) packages_site=true ;;
      registry/*) registry=true ;;
      # The docs site highlights Mesh with the VS Code grammar.
      tools/editors/vscode-mesh/syntaxes/*) editors=true docs_site=true ;;
      tools/editors/* | scripts/verify-m034-s04-extension.sh) editors=true ;;
      # The docs site shows meshc's version and checks its build with the
      # public-surface contract.
      compiler/meshc/Cargo.toml | scripts/lib/m034_public_surface_contract.py | scripts/lib/repo-identity.json)
        compiler=true docs_site=true deep=true non_tooling=true ;;
      # Prose nothing builds or tests.
      docs/* | articles/* | README.md | CONTRIBUTING.md | CODE_OF_CONDUCT.md | SECURITY.md | SUPPORT.md | LICENSE | AGENTS.md | mesh-ai-readiness-plan.md) ;;
      compiler/*/Cargo.toml | compiler/*/Cargo.lock | compiler/*/build.rs | compiler/*/.cargo/* | \
      compiler/*.c | compiler/*.cc | compiler/*.cpp | compiler/*.h | compiler/*.hpp | \
      compiler/*.s | compiler/*.S | compiler/*.asm | compiler/*.a | compiler/*.so | compiler/*.dylib | compiler/*.dll | \
      compiler/*.sh | compiler/*.ps1 | compiler/*.py | compiler/*.cmake | compiler/*/CMakeLists.txt)
        compiler=true deep=true non_tooling=true ;;
      compiler/mesh-fmt/src/* | compiler/mesh-fmt/tests/* | \
      compiler/mesh-lint/src/* | compiler/mesh-lint/tests/* | \
      compiler/mesh-lsp/src/* | compiler/mesh-lsp/tests/* | \
      compiler/meshc/tests/tooling_e2e.rs | compiler/meshc/tests/e2e_lsp.rs | compiler/meshc/tests/e2e_fmt.rs)
        case "$path" in
          *.rs | *.mpl | *.snap) tooling_only=true compiler=true ;;
          *) compiler=true deep=true non_tooling=true ;;
        esac ;;
      compiler/mesh-lexer/src/* | compiler/mesh-lexer/tests/* | \
      compiler/mesh-parser/src/* | compiler/mesh-parser/tests/* | \
      compiler/mesh-typeck/src/* | compiler/mesh-typeck/tests/* | compiler/meshc/tests/e2e_language_fixes.rs)
        case "$path" in
          *.rs | *.mpl | *.snap) compiler=true non_tooling=true ;;
          *) compiler=true deep=true non_tooling=true ;;
        esac ;;
      # The Rust suites read examples/, tests/, packages/, scripts/ and more.
      *) compiler=true deep=true non_tooling=true ;;
    esac
  done
fi

if [[ "$non_tooling" == true ]]; then tooling_only=false; fi

printf '%s\n' "compiler=$compiler" "docs_site=$docs_site" "packages_site=$packages_site" \
  "registry=$registry" "editors=$editors" "tooling_only=$tooling_only" "deep=$deep" \
  "parity_baseline=$parity_baseline"
