#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
readonly SCRIPT_PATH="${ROOT_DIR}/scripts/ci-changed-areas.sh"
readonly AREAS="compiler docs_site packages_site registry editors tooling_only deep parity_baseline"

# expect "<changed paths>" "<areas that must be true, space separated>"
expect() {
  local actual expected="" area
  actual="$(printf '%s' "$1" | bash "${SCRIPT_PATH}")"
  for area in $AREAS; do
    if [[ " $2 " == *" $area "* ]]; then
      expected+="$area=true"$'\n'
    else
      expected+="$area=false"$'\n'
    fi
  done
  [[ "$actual" == "${expected%$'\n'}" ]] || {
    printf 'contract failure: %q -> [%s], expected [%s]\n' "$1" "$actual" "$expected" >&2
    exit 1
  }
}

expect $'website/docs/index.md\nwebsite/docs/.vitepress/theme/components/landing/Hero.vue' "docs_site"
expect "compiler/mesh-typeck/src/infer.rs" "compiler"
expect "compiler/mesh-lexer/tests/lexer.rs" "compiler"
expect "compiler/mesh-parser/src/lib.rs" "compiler"
expect "somewhere/new.txt" "compiler deep"
expect "registry/src/main.rs" "registry"
expect "packages-website/src/app.html" "packages_site"
expect "tools/editors/vscode-mesh/syntaxes/mesh.tmLanguage.json" "docs_site editors"
expect "website/docs/docs/tooling/index.md" "docs_site editors"
expect "website/docs/public/install.sh" "compiler docs_site deep"
expect $'README.md\ndocs/native-packages.md' ""
expect $'AGENTS.md\nmesh-ai-readiness-plan.md' ""
expect $'.github/ISSUE_TEMPLATE/bug_report.yml\n.github/CODEOWNERS\n.github/pull_request_template.md\n.github/dependabot.yml' ""
expect "" ""
expect ".github/workflows/deploy.yml" "compiler docs_site packages_site registry editors deep parity_baseline"
expect "scripts/ci-changed-areas.sh" "compiler docs_site packages_site registry editors deep parity_baseline"

expect $'compiler/mesh-fmt/src/lib.rs\ncompiler/mesh-lint/tests/corpus.rs\ncompiler/mesh-lsp/src/lib.rs' "compiler tooling_only"
expect "compiler/mesh-fmt/tests/snapshots/a.snap" "compiler tooling_only"
expect $'compiler/mesh-lsp/tests/a.rs\ncompiler/mesh-typeck/src/infer.rs' "compiler"
expect $'compiler/mesh-lint/src/lib.rs\nREADME.md' "compiler tooling_only"
expect $'compiler/mesh-lsp/src/lib.rs\nwebsite/docs/index.md' "compiler docs_site tooling_only"
expect $'compiler/mesh-fmt/src/lib.rs\ncompiler/meshc/tests/e2e_fmt.rs' "compiler tooling_only"
expect $'compiler/mesh-typeck/src/lib.rs\ncompiler/meshc/tests/e2e_language_fixes.rs' "compiler"
expect $'compiler/mesh-fmt/src/lib.rs\ncompiler/mesh-rt/src/lib.rs' "compiler deep"
expect $'compiler/mesh-rt/src/lib.rs\ncompiler/mesh-fmt/src/lib.rs' "compiler deep"
for path in compiler/mesh-codegen/src/lib.rs compiler/meshc/tests/support/test_artifacts.rs \
  compiler/mesh-fmt/Cargo.toml compiler/mesh-lsp/tests/nested/Cargo.toml \
  compiler/mesh-parser/build.rs compiler/mesh-lexer/tests/helper.c \
  compiler/mesh-fmt/src/new-input.xyz compiler/mesh-parser/tests/unknown.xyz \
  compiler/mesh-lsp/src/script.sh Cargo.toml Cargo.lock scripts/verify-postgres-jobs.sh \
  tests/e2e/durable_jobs/main.mpl tools/performance/run.py; do
  expect "$path" "compiler deep"
done
# Proof kernels, adapters, assurance, and replay packaging require the
# full compiler/platform gates rather than the focused tooling lane.
for path in compiler/mesh-verify-core/src/proof.rs compiler/meshc/src/verify.rs \
  compiler/meshc/tests/e2e_native_verification.rs proof/native-verification/DependentJudgments.lean \
  scripts/native-verification-install-smoke.py scripts/native_verification_evidence.py; do
  expect "$path" "compiler deep"
done
expect "compiler/meshc/Cargo.toml" "compiler docs_site deep"
for path in scripts/jobs-parity.py scripts/jobs-parity-profiles.json \
  scripts/lib/jobs_parity_fault.py scripts/tests/test_jobs_parity_fault.py \
  scripts/fixtures/jobs-parity-oban/lib/app.ex tests/e2e/durable_jobs/.parity/worker_identity.c \
  tools/performance/versions.env scripts/ci-x86_64-linux-gnu-clang .cargo/config.toml; do
  expect "$path" "compiler deep parity_baseline"
done

all="$(bash "${SCRIPT_PATH}" --all </dev/null)"
[[ "$all" == $'compiler=true\ndocs_site=true\npackages_site=true\nregistry=true\neditors=true\ntooling_only=false\ndeep=true\nparity_baseline=true' ]]
[[ "$(printf '%s\0' $'compiler/mesh-fmt/tests/a\nunknown.rs' | bash "${SCRIPT_PATH}" --null)" == "$(printf '%s' 'compiler/mesh-fmt/tests/a.rs' | bash "${SCRIPT_PATH}")" ]]
[[ "$(printf '%s\0' $'tests/e2e/durable_jobs/.parity/a\nb' | bash "${SCRIPT_PATH}" --null)" == "$(printf '%s' 'tests/e2e/durable_jobs/.parity/a' | bash "${SCRIPT_PATH}")" ]]

printf 'ci changed areas contract passed\n'
