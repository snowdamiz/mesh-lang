#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
mkdir -p "$root/.tmp"
scratch="$(mktemp -d "$root/.tmp/ci-whitespace-base.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT

guard="$(ruby -ryaml -e '
  options = Psych::VERSION.to_i >= 4 ? { aliases: true } : {}
  workflow = YAML.load_file(ARGV.fetch(0), **options)
  puts workflow.fetch("jobs").fetch("whitespace-guard").fetch("steps").find {
    |step| step["name"] == "Verify incoming diff is whitespace-clean"
  }.fetch("run")
' "$root/.github/workflows/authoritative-verification.yml")"

mkdir "$scratch/scripts"
cp "$root/scripts/verify-no-sidecar-files.sh" "$root/scripts/verify-whitespace.sh" "$scratch/scripts/"
cd "$scratch"
git init -q
git config user.name 'Mesh CI fixture'
git config user.email fixture@example.invalid
git config core.hooksPath /dev/null

commit() {
  git add -- .
  git commit -qm "$1"
  git rev-parse HEAD
}

printf 'clean\n' > original.txt
verified="$(commit base)"
printf 'retained trailing whitespace \n' > bad.txt
cancelled="$(commit cancelled)"
printf 'unrelated clean line\n' > next.txt
commit next >/dev/null

EVENT=push DIFF_BASE="$cancelled" bash -c "$guard" >/dev/null
reject() {
  local base="$1" expected="$2" output
  if output="$(EVENT=push DIFF_BASE="$base" bash -c "$guard" 2>&1)"; then
    printf 'guard accepted an unverified change: %s\n' "$expected" >&2
    exit 1
  fi
  grep -Fq "$expected" <<<"$output" || {
    printf 'guard failed for the wrong reason:\n%s\n' "$output" >&2
    exit 1
  }
}
reject "$verified" bad.txt
reject '' bad.txt

printf 'clean\n' > bad.txt
clean="$(commit clean)"
printf 'metadata\n' > ._sidecar
git add -f -- ._sidecar
cancelled="$(commit cancelled-sidecar)"
printf 'another clean line\n' > next.txt
commit next-sidecar >/dev/null
EVENT=push DIFF_BASE="$cancelled" bash -c "$guard" >/dev/null
reject "$clean" ._sidecar
reject '' ._sidecar

printf 'CI whitespace comparison contract passed\n'
