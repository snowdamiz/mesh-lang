#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
readonly ROOT_DIR
readonly ARTIFACT_DIR="$ROOT_DIR/.tmp/workflows"
readonly SUMMARY_PATH="$ARTIFACT_DIR/summary.txt"

fail() {
  printf 'verify-workflows: %s\n' "$1" >&2
  exit 1
}

require_file() {
  local relative_path="$1"
  [[ -f "$ROOT_DIR/$relative_path" ]] || fail "missing $relative_path"
}

require_text() {
  local relative_path="$1"
  local expected="$2"
  grep -F -q -- "$expected" "$ROOT_DIR/$relative_path" ||
    fail "$relative_path is missing: $expected"
}

main() {
  local workflows=(
    ".github/workflows/autonomous-cluster-proof.yml"
    ".github/workflows/authoritative-verification.yml"
    ".github/workflows/compatibility-matrix.yml"
    ".github/workflows/performance-smoke.yml"
    ".github/workflows/release.yml"
  )

  mkdir -p "$ARTIFACT_DIR"
  for workflow in "${workflows[@]}"; do
    require_file "$workflow"
  done

  ruby -ryaml -e '
    options = Psych::VERSION.to_i >= 4 ? { aliases: true } : {}
    ARGV.each { |path| YAML.load_file(path, **options) }
  ' "${workflows[@]/#/$ROOT_DIR/}" || fail "workflow YAML parsing failed"

  ruby -ryaml - "$ROOT_DIR" <<'RUBY' || fail "CI routing contract failed"
root = ARGV.fetch(0)
options = Psych::VERSION.to_i >= 4 ? { aliases: true } : {}
load_workflow = ->(name) { YAML.load_file("#{root}/.github/workflows/#{name}.yml", **options) }
def assert_policy(condition, message)
  abort(message) unless condition
end

%w[authoritative-verification compatibility-matrix performance-smoke].each do |name|
  workflow = load_workflow.call(name)
  assert_policy(workflow.fetch("concurrency").fetch("cancel-in-progress") == "${{ github.event_name == 'pull_request' }}",
                "#{name} must cancel superseded PRs without cancelling main")
end
performance = load_workflow.call("performance-smoke")
assert_policy(performance.fetch("concurrency").fetch("group").include?("github.run_id"),
              "performance smoke must keep distinct non-PR runs")

compat = load_workflow.call("compatibility-matrix").fetch("jobs").fetch("compatibility")
assert_policy(compat.fetch("continue-on-error") == "${{ github.event_name == 'pull_request' }}",
              "main compatibility must fail if a release-profile build fails")
assert_policy(compat.fetch("steps").count { |step| step["run"].to_s.include?("-p mesh-rt -p mesh-test-rt") } == 2,
              "native and musl compatibility must build standalone release runtimes")

authoritative = load_workflow.call("authoritative-verification").fetch("jobs")
postgres = authoritative.fetch("postgres-compatibility")
assert_policy(postgres.fetch("strategy").fetch("matrix").fetch("os") == %w[ubuntu-24.04 macos-15],
              "PostgreSQL compatibility must cover Linux and macOS")
steps = postgres.fetch("steps")
%w[17.11 18.7 19.0].each do |version|
  version_steps = steps.select { |step| step.dig("env", "POSTGRES_VERSION") == version }
  assert_policy(version_steps.any? { |step| step.dig("env", "POSTGRES_SHA256").to_s.match?(/\A[0-9a-f]{64}\z/) },
                "PostgreSQL #{version} must have a pinned source checksum")
  bin_dir = "${{ runner.temp }}/postgres-#{version}/bin"
  %w[--compatibility --effect-fence].each do |flag|
    assert_policy(version_steps.any? { |step| step.dig("env", "PG_BIN_DIR") == bin_dir && step["run"].to_s.include?(flag) },
                  "PostgreSQL #{version} must run #{flag} against its own installation")
  end
  assert_policy(steps.any? { |step| step.dig("with", "name") == "jobs-postgres-#{version}-${{ matrix.os }}" },
                "PostgreSQL #{version} must upload separate evidence")
end

release = load_workflow.call("release")
events = release.fetch("on") { release.fetch(true) }
push = events.fetch("push")
assert_policy(push.fetch("tags") == ["v*"], "version tags must trigger release verification")
assert_policy(push.fetch("branches") == ["main"], "installer changes must trigger only on main")
paths = push.fetch("paths")
assert_policy(paths.include?("tools/install/**") && paths.include?("website/docs/public/install.*"),
              "both installer copies must trigger release verification")
assert_policy(paths.include?("scripts/verify-m034-s03.sh") && paths.include?("scripts/verify-m034-s03.ps1"),
              "both installer verifiers must trigger release verification")
assert_policy(!paths.include?("compiler/**") && !paths.include?("**"), "ordinary builds must not trigger packaging")
assert_policy(events.key?("schedule") && events.fetch("workflow_dispatch").fetch("inputs").key?("installer_verification_only"),
              "packaging must also run periodically and on demand")
jobs = release.fetch("jobs")
assert_policy(jobs.fetch("release").fetch("needs").sort ==
              %w[authoritative-live-proof cryptographic-release-evidence cryptographic-fuzz verify-merged-release-assets].sort,
              "publication must retain every release proof")
assert_policy(jobs.fetch("release").fetch("if") == "startsWith(github.ref, 'refs/tags/v')",
              "non-tag runs must never publish a release")
RUBY

  require_text ".github/workflows/autonomous-cluster-proof.yml" "workflow_call:"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "schedule:"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/checkout@v6"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/cache/restore@v5"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/cache/save@v5"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/upload-artifact@v7"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "cargo run -p meshc --locked -- proof docker-autoscaling"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "cargo run -p meshc --locked -- proof autonomous-performance"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "cargo run -p meshc --locked -- proof autonomous-chaos"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "--duration-seconds 10 --cycle-millis 10 --allow-short"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "path: target/proof/**"

  # The proof runs nightly and on release tags, where it reports without
  # gating the release; it is not wired into per-push verification.
  require_text ".github/workflows/release.yml" "uses: ./.github/workflows/autonomous-cluster-proof.yml"

  {
    printf 'workflow_yaml=passed\n'
    printf 'ci_routing_contract=passed\n'
    printf 'autonomous_proof_contract=passed\n'
    printf 'nightly_schedule=passed\n'
    printf 'release_wiring=passed\n'
    printf 'removed_workflow_references=absent\n'
  } >"$SUMMARY_PATH"

  printf 'verify-workflows: ok (%s)\n' "$SUMMARY_PATH"
}

main "$@"
