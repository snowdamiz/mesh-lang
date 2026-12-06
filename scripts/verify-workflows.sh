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
    ".github/workflows/changes.yml"
    ".github/workflows/build-cache-experiment.yml"
    ".github/workflows/autonomous-cluster-proof.yml"
    ".github/workflows/authoritative-verification.yml"
    ".github/workflows/compatibility-matrix.yml"
    ".github/workflows/performance-smoke.yml"
    ".github/workflows/release.yml"
    ".github/workflows/authoritative-live-proof.yml"
    ".github/workflows/deploy.yml"
    ".github/workflows/deploy-services.yml"
    ".github/workflows/extension-release-proof.yml"
    ".github/workflows/publish-extension.yml"
    ".github/workflows/release-branch.yml"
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

def assert_expression(actual, expected, message)
  normalize = ->(expression) { expression.to_s.sub(/\A\$\{\{\s*/, "").sub(/\s*\}\}\z/, "").split.join(" ") }
  assert_policy(normalize.call(actual) == normalize.call(expected), "#{message}: #{actual.inspect}")
end

def events(workflow)
  workflow.fetch("on") { workflow.fetch(true) }
end

# The official actions below use Node 24, including the uploader nested
# inside upload-pages-artifact v5. Node used by application builds is separate.
action_versions = {
  "checkout" => "v7", "cache" => "v6", "cache/restore" => "v6", "cache/save" => "v6",
  "upload-artifact" => "v7", "download-artifact" => "v8", "setup-node" => "v7",
  "configure-pages" => "v6", "deploy-pages" => "v5", "upload-pages-artifact" => "v5",
  "setup-python" => "v7"
}
npm_caches = {
  ["authoritative-verification", "docs-and-sites"] => %w[website/package-lock.json packages-website/package-lock.json],
  ["authoritative-verification", "vscode-extension"] => %w[tools/editors/vscode-mesh/package-lock.json],
  ["extension-release-proof", "proof"] => %w[tools/editors/vscode-mesh/package-lock.json],
  ["deploy", "build"] => %w[website/package-lock.json]
}
uncached_node_jobs = [%w[deploy-services deploy-registry], %w[deploy-services deploy-packages-website]]
node_jobs = []
Dir.glob("#{root}/.github/workflows/*.{yml,yaml}").each do |path|
  name = File.basename(path, File.extname(path))
  workflow = YAML.load_file(path, **options)
  workflow.fetch("jobs").each do |job_name, job|
    job.fetch("steps", []).each do |step|
      action, ref = step["uses"].to_s.split("@", 2)
      next unless action&.start_with?("actions/")
      short_name = action.delete_prefix("actions/")
      expected = action_versions[short_name]
      if name == "registry-locked-qualification" && job_name == "registry" && short_name == "checkout"
        expected = "3d3c42e5aac5ba805825da76410c181273ba90b1" # v7.0.1
      end
      assert_policy(!expected || ref == expected, "#{name}/#{job_name}: #{action} must use #{expected}")
      next unless short_name == "setup-node"
      job_key = [name, job_name]
      node_jobs << job_key
      inputs = step.fetch("with")
      assert_policy(inputs.fetch("node-version").to_s == "22", "#{name}/#{job_name}: builds require Node 22")
      if npm_caches.key?(job_key)
        assert_policy(inputs["cache"] == "npm" && inputs["cache-dependency-path"].to_s.split == npm_caches.fetch(job_key),
                      "#{name}/#{job_name}: retain explicit npm cache and lockfiles")
      else
        assert_policy(inputs["package-manager-cache"] == false && !inputs.key?("cache"),
                      "#{name}/#{job_name}: do not introduce automatic package caching")
      end
    end
  end
end
assert_policy(node_jobs.sort == (npm_caches.keys + uncached_node_jobs).sort, "Node setup job coverage changed")

publish_extension = load_workflow.call("publish-extension").fetch("jobs").fetch("publish")
publish_steps = publish_extension.fetch("steps").select { |step| step["uses"].to_s.start_with?("HaaLeo/publish-vscode-extension@") }
assert_policy(publish_extension.fetch("needs").sort == %w[proof secrets-preflight] &&
              publish_steps.size == 2 && publish_steps.all? { |step|
                step["uses"] == "HaaLeo/publish-vscode-extension@1b8df468b849f76a143b8c18bf0ffa2075398d12" &&
                step.dig("with", "extensionFile") == "${{ needs.proof.outputs.verified_vsix_path }}" &&
                step.dig("with", "skipDuplicate") == true
              }, "extension publication must use the Node 24 publisher with the proof-verified VSIX")

pages = load_workflow.call("deploy").fetch("jobs")
pages_upload = pages.fetch("build").fetch("steps").find { |step| step["uses"] == "actions/upload-pages-artifact@v5" }
assert_policy(pages_upload && pages_upload.fetch("with") == {
                "path" => "website/docs/.vitepress/dist", "include-hidden-files" => true
              }, "Pages must retain the previous archive contents and default github-pages artifact")
assert_policy(pages.fetch("deploy").fetch("needs") == "build" &&
              pages.fetch("deploy").fetch("steps").any? { |step| step["uses"] == "actions/deploy-pages@v5" && step["id"] == "deployment" },
              "Pages deployment must consume the built artifact")

compiler = "needs.changes.outputs.compiler != 'false'"
deep = "needs.changes.outputs.deep != 'false'"
full_pr = "github.event_name != 'pull_request' || #{deep}"
full_compiler = "github.event_name != 'pull_request' || needs.changes.outputs.tooling_only != 'true' || #{deep}"
not_schedule = "github.event_name != 'schedule'"
full_pg = "#{not_schedule} && (#{full_pr})"
baseline = "(github.event_name == 'schedule' || github.event_name == 'workflow_dispatch' || needs.changes.outputs.parity_baseline != 'false')"
cancellable = "github.event_name == 'pull_request' || github.event_name == 'push'"

{
  "authoritative-verification" => "authoritative-verification",
  "compatibility-matrix" => "compatibility",
  "performance-smoke" => "performance-smoke"
}.each do |name, group|
  workflow = load_workflow.call(name)
  concurrency = workflow.fetch("concurrency")
  assert_expression(concurrency.fetch("cancel-in-progress"), cancellable,
                    "#{name} must cancel superseded PR and main pushes only")
  assert_policy(concurrency.fetch("group") == "#{group}-${{ (#{cancellable}) && github.ref || github.run_id }}",
                "#{name} must group pushes/PRs by ref and isolate manual/scheduled runs")
  triggers = events(workflow)
  %w[pull_request push workflow_dispatch].each do |event|
    assert_policy(triggers.key?(event), "#{name} missing #{event} trigger")
  end
  assert_policy(triggers.fetch("push").fetch("branches") == ["main"], "#{name} must only run branch pushes on main")
  %w[pull_request push].each do |event|
    assert_policy(!(triggers[event] || {}).key?("paths"), "#{name} must not drop unknown compiler paths before classification")
  end
end

changes = load_workflow.call("changes")
change_job = changes.fetch("jobs").fetch("changes")
areas = %w[compiler docs_site packages_site registry editors tooling_only deep parity_baseline]
assert_policy(events(changes).fetch("workflow_call").fetch("outputs").keys.sort == (areas + ["base_sha"]).sort, "classifier workflow outputs drifted")
areas.each do |area|
  assert_expression(events(changes).fetch("workflow_call").fetch("outputs").fetch(area).fetch("value"),
                    "jobs.changes.outputs.#{area}", "must forward #{area} from classifier job")
  assert_expression(change_job.fetch("outputs").fetch(area), "steps.areas.outputs.#{area}", "must forward #{area} from classifier step")
end
assert_expression(events(changes).fetch("workflow_call").fetch("outputs").fetch("base_sha").fetch("value"),
                  "jobs.changes.outputs.base_sha", "must forward comparison base from classifier job")
assert_expression(change_job.fetch("outputs").fetch("base_sha"), "steps.areas.outputs.base_sha", "must forward comparison base from classifier step")
classifier = change_job.fetch("steps").find { |step| step["id"] == "areas" }.fetch("run")
assert_policy(classifier.include?('if [[ "$workflow" == authoritative-verification.yml ]]; then') &&
              classifier.include?('event_filter=(--event push)') &&
              classifier.include?('"${event_filter[@]}" --status success'),
              "baseline-only nightly runs must not advance the authoritative push diff base")
assert_policy(classifier.include?('git diff --name-only --no-renames -z') &&
              classifier.include?('ci-changed-areas.sh --null') &&
              classifier.include?('ci-changed-areas.sh --all') &&
              classifier.include?('echo "base_sha=$base"') && classifier.include?('echo "base_sha="'),
              "classifier must handle exact paths and missing bases")

performance = load_workflow.call("performance-smoke").fetch("jobs")
assert_expression(performance.fetch("smoke").fetch("if"), "#{compiler} && (#{full_compiler})",
                  "performance smoke must skip only narrow tooling PRs among compiler changes")
assert_policy(performance.fetch("smoke").fetch("needs") == "changes", "performance smoke must wait for classification")
assert_policy(performance.fetch("changes").fetch("uses") == "./.github/workflows/changes.yml", "performance smoke must use the shared classifier")

compat = load_workflow.call("compatibility-matrix").fetch("jobs").fetch("compatibility")
assert_expression(compat.fetch("if"), "#{compiler} && (#{full_pr})",
                  "platform compatibility must cover deep PRs and every compiler change on main/manual")
assert_expression(compat.fetch("continue-on-error"), "github.event_name == 'pull_request'",
                  "main compatibility must fail if a release-profile build fails")
targets = compat.fetch("strategy").fetch("matrix").fetch("include").map { |row| row.fetch("target") }
assert_policy(targets.sort == %w[x86_64-apple-darwin aarch64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-unknown-linux-musl x86_64-pc-windows-msvc].sort,
              "platform compatibility must retain all six targets")
assert_policy(compat.fetch("steps").count { |step| step["run"].to_s.include?("-p mesh-rt -p mesh-test-rt") } == 2,
              "native and musl compatibility must build standalone release runtimes")

authoritative_workflow = load_workflow.call("authoritative-verification")
assert_policy(events(authoritative_workflow).fetch("schedule") == [{"cron" => "23 4 * * *"}], "one nightly Jobs baseline schedule is required")
authoritative = authoritative_workflow.fetch("jobs")
assert_expression(authoritative.fetch("whitespace-guard").fetch("if"), not_schedule, "nightly must not run whitespace guard")
guard = authoritative.fetch("whitespace-guard")
assert_policy(guard.fetch("needs") == "changes", "whitespace guard must use the classified comparison base")
assert_policy(guard.fetch("steps").any? { |step| step["run"] == "bash scripts/tests/ci-whitespace-base.test.sh" },
              "guard must exercise the cancelled-push comparison contract")
guard_step = guard.fetch("steps").find { |step| step["name"] == "Verify incoming diff is whitespace-clean" }
assert_expression(guard_step.dig("env", "DIFF_BASE"), "needs.changes.outputs.base_sha", "guard must reuse the last verified base")
assert_policy(guard_step.fetch("run").include?('range="$DIFF_BASE..HEAD"') &&
              guard_step.fetch("run").include?('git mktree </dev/null') &&
              !guard_step.fetch("run").include?("github.event.before"),
              "guard must cover cancelled main runs and fail closed on a missing comparison base")

%w[formatting rust-core].each do |job|
  assert_expression(authoritative.fetch(job).fetch("if"), "#{not_schedule} && #{compiler}", "nightly must not run #{job}")
end
assert_expression(authoritative.fetch("docs-examples").fetch("if"), "#{not_schedule} && needs.changes.outputs.docs_site == 'true' && needs.changes.outputs.compiler == 'false'", "docs-only example routing changed")
assert_expression(authoritative.fetch("docs-and-sites").fetch("if"), "#{not_schedule} && (needs.changes.outputs.docs_site == 'true' || needs.changes.outputs.packages_site == 'true' || needs.changes.outputs.editors == 'true' || #{compiler})", "docs and sites routing changed")
assert_expression(authoritative.fetch("vscode-extension").fetch("if"), "#{not_schedule} && needs.changes.outputs.editors == 'true'", "editor routing changed")

core = authoritative.fetch("rust-core")
assert_expression(core.fetch("strategy").fetch("matrix").fetch("shard"),
                  %q[fromJSON(github.event_name == 'pull_request' && needs.changes.outputs.tooling_only == 'true' && needs.changes.outputs.deep == 'false' && '["tooling"]' || '["workspace","e2e-proof"]')],
                  "full core matrix must be the fallback, including main and dispatch")
assert_expression(core.fetch("services").fetch("postgres").fetch("image"),
                  "matrix.shard == 'e2e-proof' && 'postgres:17' || ''", "only E2E must provision PostgreSQL")
core_steps = core.fetch("steps").to_h { |step| [step["name"], step] }
pg_service = core.fetch("services").fetch("postgres")
pg_env = pg_service.fetch("env")
assert_policy(pg_env["POSTGRES_USER"] == "mesh_jobs_ci" && pg_env["POSTGRES_DB"] == "mesh_jobs_ci" &&
              pg_env["POSTGRES_PASSWORD"] == "mesh_jobs_ci_test_only" &&
              pg_env["POSTGRES_HOST_AUTH_METHOD"] == "scram-sha-256" &&
              pg_env["POSTGRES_INITDB_ARGS"] == "--auth-local=trust --auth-host=scram-sha-256",
              "disposable CI database must use SCRAM on TCP")
pg_url = "postgresql://#{pg_env.fetch('POSTGRES_USER')}:#{pg_env.fetch('POSTGRES_PASSWORD')}@127.0.0.1:" +
         %q[${{ job.services.postgres.ports['5432'] }}/] + pg_env.fetch("POSTGRES_DB") + "?sslmode=disable"
["Prove durable jobs on PostgreSQL", "Prove PostgreSQL and SQLite drivers"].each do |name|
  assert_policy(core_steps.fetch(name).dig("env", "MESH_TEST_DATABASE_URL") == pg_url,
                "#{name} must use the disposable SCRAM service")
end

assert_policy(core_steps.fetch("Run compiler E2E tests").fetch("run").include?("--test e2e_fmt"),
              "full compiler verification must retain the formatter E2E suite")
assert_policy(core_steps.fetch("Cargo cache").dig("with", "key").include?("matrix.shard == 'tooling' && 'e2e-proof'"),
              "the focused tooling shard must reuse the main E2E cache")
tooling = core_steps.fetch("Verify formatter, linter and LSP")
assert_expression(tooling.fetch("if"), "matrix.shard == 'tooling'", "tooling shard gate changed")
[
  "cargo metadata --locked --offline --no-deps --format-version 1 | python3 scripts/tests/ci-tooling-dependencies.test.py",
  "cargo test --locked -p mesh-fmt -p mesh-lint -p mesh-lsp -p mesh-pkg -p meshpkg",
  "cargo build --locked -p meshc -p mesh-rt -p mesh-test-rt",
  "cargo test --locked -p meshc --test tooling_e2e --test e2e_lsp --test e2e_fmt",
  './target/debug/meshc lint "$path"', './target/debug/meshc fmt --check "$path"'
].each { |command| assert_policy(tooling.fetch("run").include?(command), "tooling shard missing #{command}") }
%w[workspace e2e-proof].zip(["Run core workspace tests", "Run compiler E2E tests"]).each do |shard, name|
  assert_expression(core_steps.fetch(name).fetch("if"), "matrix.shard == '#{shard}'", "#{name} shard changed")
end
["Prove durable jobs on PostgreSQL", "Prove PostgreSQL and SQLite drivers"].each do |name|
  assert_expression(core_steps.fetch(name).fetch("if"), "matrix.shard == 'e2e-proof'", "#{name} shard changed")
end

# Native checking is the ordinary workspace contract; keep the external
# oracle and formal toolchains isolated from the checker-free lanes.
%w[rust-core native-verification-core native-verification-cli].each do |job_name|
  job = authoritative.fetch(job_name)
  steps = job.fetch("steps")
  assert_policy(steps.none? { |step| step["name"].to_s.match?(/Install pinned (law verifier solver|Mesh proof checker)/i) },
                "#{job_name} must not provision reference checkers")
end
%w[rust-core native-verification-cli].each do |job_name|
  assert_policy(authoritative.fetch(job_name).fetch("steps").any? { |step| step["name"] == "Require a checker-free environment" },
                "#{job_name} must assert checker absence")
end
%w[native-verification-core native-verification-cli reference-compiler-audits native-verification-reference].each do |job_name|
  assert_expression(authoritative.fetch(job_name).fetch("if"), "#{not_schedule} && #{compiler} && (#{full_compiler})",
                    "#{job_name} must run for affected compiler changes, skipping only pure tooling PRs and Jobs nightlies")
end
native_core = authoritative.fetch("native-verification-core")
assert_policy(native_core.fetch("strategy").fetch("matrix").fetch("os") == %w[ubuntu-latest macos-15 windows-latest],
              "native verifier tests must cover Linux, the supported macOS ARM64 release runner, and Windows")
assert_expression(native_core.fetch("runs-on"), "matrix.os", "native verifier must run on every platform in its matrix")
assert_policy(native_core.fetch("steps").any? { |step| step["run"].to_s.include?("cargo test --locked -p mesh-verify-core") },
              "native verifier core tests must run on every selected platform")
reference = authoritative.fetch("reference-compiler-audits").fetch("steps")
["Install pinned law verifier solver", "Install pinned Mesh proof checker"].each do |name|
  assert_policy(reference.any? { |step| step["name"] == name },
                "#{name} must remain provisioned in the explicit reference audit lane")
end
assert_policy(reference.any? { |step| step["name"] == "Preserve trusted policy inventories with the candidate default" },
              "candidate native default must preserve inventories generated by the trusted base")
formal = authoritative.fetch("native-verification-reference").fetch("steps")
assert_policy(formal.any? { |step| step["run"].to_s.include?("DependentJudgments.lean") },
              "formal and pinned reference maintenance must remain exercised")
postgres = authoritative.fetch("postgres-compatibility")
assert_expression(postgres.fetch("if"), "github.event_name == 'schedule' || (#{compiler} && (#{full_compiler}))",
                  "PG compatibility must run for every non-tooling compiler change and nightly")
assert_expression(postgres.fetch("strategy").fetch("matrix").fetch("os"),
                  %q[fromJSON((github.event_name == 'schedule' || (github.event_name == 'pull_request' && needs.changes.outputs.deep == 'false')) && '["ubuntu-24.04"]' || '["ubuntu-24.04","macos-15"]')],
                  "ordinary PR and nightly must run Linux only; full runs must include macOS")
steps = postgres.fetch("steps")
pins = {
  "17.11" => "dd27f2b3c59e73ed14aa3324901242bf69a032a6347805f274e6260322d42979",
  "18.7" => "441dfae4280cae3e0425e5f876f80559fb0731c140f1aae22b3e5a54d0411bfd",
  "19.0" => "a89fd70efbad6a08c7dbed8d4872e3af30170d9e5ca9dc7906523be95b4e692d"
}
pg_steps = steps.to_h { |step| [step["name"], step] }
%w[17.11 18.7 19.0].each do |version|
  major = version.split(".").first
  build = pg_steps.fetch("Build PostgreSQL #{version} with TLS")
  proof = pg_steps.fetch("Prove the driver, database APIs, and durable Jobs (#{version})")
  fence = pg_steps.fetch("Prove the scoped Jobs effect fence (#{version})")
  record = pg_steps.fetch("Record PostgreSQL #{version} results")
  upload = pg_steps.fetch("Save PostgreSQL #{version} proof")
  gate = major == "17" ? not_schedule : full_pg
  build_gate = major == "17" ? "" : "#{full_pg} && "
  assert_expression(build.fetch("if"), "#{build_gate}!cancelled() && steps.pg-cache.outcome == 'success'", "PG #{version} build must be independent of other versions")
  assert_policy(build.dig("env", "POSTGRES_VERSION") == version &&
                build.dig("env", "POSTGRES_SHA256") == pins.fetch(version),
                "PostgreSQL #{version} must have a pinned source checksum")
  bin_dir = "${{ runner.temp }}/postgres-#{version}/bin"
  [proof, fence].each do |step|
    assert_expression(step.fetch("if"), "#{gate} && !cancelled() && steps.pg-build-#{major}.outcome == 'success'", "PG #{version} proofs must be independent after successful provisioning")
    assert_policy(step.dig("env", "PG_BIN_DIR") == bin_dir && step.dig("env", "POSTGRES_VERSION") == version, "PG #{version} proof must use its own installation")
  end
  assert_policy(proof.fetch("run").include?('--compatibility "$POSTGRES_VERSION" --parity-driver-check --j6-roles') &&
                proof.fetch("run").include?("--live-only") == (major != "17"),
                "PG #{version} must retain live tests and only PG 17 may repeat unit tests")
  assert_policy(fence.fetch("run").include?("--effect-fence"), "PG #{version} must retain effect fence")
  [record, upload].each do |step|
    assert_expression(step.fetch("if"), "always() && #{gate}", "PG #{version} must save independent results only when selected")
  end
  assert_policy(upload.dig("with", "name") == "jobs-postgres-#{version}-${{ matrix.os }}", "PG #{version} must upload separate evidence")
end
assert_expression(pg_steps.fetch("Read Jobs baseline BEAM versions").fetch("if"),
                  "!cancelled() && runner.os == 'Linux' && #{baseline} && steps.pg-build-17.outcome == 'success'",
                  "baseline may only run on selected Linux 17.11")
assert_expression(pg_steps.fetch("Install BEAM for the Jobs baseline").fetch("if"),
                  "!cancelled() && runner.os == 'Linux' && steps.jobs-beam-versions.outcome == 'success'", "BEAM install must follow selected baseline")
paired = pg_steps.fetch("Prove paired Mesh and Oban recovery on Linux")
assert_expression(paired.fetch("if"), "!cancelled() && runner.os == 'Linux' && steps.jobs-beam.outcome == 'success'", "baseline must not depend on unrelated PG proofs")
assert_policy(paired.dig("env", "POSTGRES_VERSION") == "17.11" &&
              paired.dig("env", "PG_BIN_DIR") == "${{ runner.temp }}/postgres-17.11/bin" &&
              paired.fetch("run").include?("--mesh-ref 7c1620563614a04a573aef806a6d019a2af4dfe9"), "baseline pins must survive routing changes")
receipt = pg_steps.fetch("Save paired Jobs baseline receipts")
assert_expression(receipt.fetch("if"), "always() && runner.os == 'Linux' && #{baseline}",
                  "baseline receipts must be independent of proof outcome and skipped when not selected")
assert_policy(receipt.dig("with", "name") == "jobs-parity-baseline-linux-17.11", "baseline artifact name changed")
%w[manifest.json harness.json mesh-toolchain.json result.json */fault.json].each do |artifact|
  assert_policy(receipt.dig("with", "path").lines.map(&:strip).include?("target/jobs-parity/*/j1-fault-*/#{artifact}"),
                "baseline receipt missing #{artifact}")
end

profiles = authoritative_workflow.fetch("env")
%w[CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG].each do |profile|
  assert_policy(profiles.fetch(profile) == "line-tables-only", "CI #{profile} must retain line tables")
end

experiment = load_workflow.call("build-cache-experiment")
assert_policy(events(experiment).keys == ["workflow_dispatch"], "build-cache trial must remain manual only")
assert_policy(events(experiment).fetch("workflow_dispatch").fetch("inputs").fetch("persist_trial_caches").fetch("default") == false,
              "build-cache trial must be restore-only by default")
compare = experiment.fetch("jobs").fetch("compare")
assert_policy(compare.fetch("strategy").fetch("matrix").fetch("cache") == %w[cargo sccache],
              "build-cache trial must compare both cache modes")
assert_policy(compare.fetch("env").fetch("SCCACHE_CACHE_SIZE") == "1G", "trial compiler cache must stay bounded")
experiment_steps = compare.fetch("steps").to_h { |step| [step["name"], step] }
assert_expression(experiment_steps.fetch("Restore Cargo cache").dig("with", "save-if"),
                  "github.ref == 'refs/heads/main' && inputs.persist_trial_caches", "trial Cargo cache writes must be explicit and main-only")
assert_policy(experiment_steps.fetch("Save bounded trial compiler cache").fetch("if").include?("github.ref == 'refs/heads/main' && inputs.persist_trial_caches"),
              "trial compiler cache writes must be explicit and main-only")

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
assert_policy(paths.include?("scripts/native-verification-install-smoke.py") &&
              paths.include?("scripts/native_verification_evidence.py"),
              "native install and exchange harness changes must trigger release verification")
assert_policy(!paths.include?("compiler/**") && !paths.include?("**"), "ordinary builds must not trigger packaging")
assert_policy(events.key?("schedule") && events.fetch("workflow_dispatch").fetch("inputs").key?("installer_verification_only"),
              "packaging must also run periodically and on demand")
jobs = release.fetch("jobs")
assert_policy(jobs.fetch("verify-native-proof-evidence").fetch("needs").sort ==
              %w[verify-musl-native-binary verify-release-assets].sort,
              "native evidence exchange must depend on all installer and musl smoke gates")
assert_policy(jobs.fetch("verify-merged-release-assets").fetch("needs").include?("verify-native-proof-evidence") &&
              jobs.fetch("verify-merged-release-assets").fetch("if").include?("needs.verify-native-proof-evidence.result == 'success'"),
              "release qualification must require native evidence exchange")
assert_policy(jobs.fetch("release").fetch("needs").sort ==
              %w[authoritative-live-proof cryptographic-release-evidence cryptographic-fuzz verify-merged-release-assets].sort,
              "publication must retain every release proof")
assert_policy(jobs.fetch("release").fetch("if") == "startsWith(github.ref, 'refs/tags/v')",
              "non-tag runs must never publish a release")
# Brew formulas must be installed only when absent, without linking them into
# the shared prefix. The build resolves LLVM and PostgreSQL dependencies by prefix.
[compat, jobs.fetch("build")].each do |job|
  llvm = job.fetch("steps").find { |step| step["name"] == "Install LLVM 21 (Homebrew)" }.fetch("run")
  assert_policy(llvm.include?("brew list --formula --versions llvm@21") &&
                llvm.include?("brew install --as-dependency --skip-link llvm@21") &&
                llvm.include?("LLVM_SYS_211_PREFIX=$(brew --prefix llvm@21)"),
                "macOS LLVM must use its own prefix without global linking")
end
pg_brew = pg_steps.fetch("Configure compiler and PostgreSQL dependencies").fetch("run")
assert_policy(pg_brew.include?("for dependency in llvm@21 bison flex openssl@3; do") &&
              pg_brew.include?('brew list --formula --versions "$dependency"') &&
              pg_brew.include?('brew install --as-dependency --skip-link "$dependency"') &&
              pg_brew.include?("LLVM_SYS_211_PREFIX=$(brew --prefix llvm@21)") &&
              pg_brew.include?('$(brew --prefix "$dependency")/bin') &&
              pg_brew.include?("POSTGRES_OPENSSL_PREFIX=$(brew --prefix openssl@3)"),
              "macOS PostgreSQL proof must use installed formula prefixes")

release_publish = jobs.fetch("release").fetch("steps")
assert_policy(release_publish.any? { |step| step["uses"] == "actions/download-artifact@v8" &&
                step.fetch("with") == {"name" => "verified-publication-assets", "path" => "artifacts/"} } &&
              release_publish.any? { |step| step["uses"] == "softprops/action-gh-release@v3" &&
                step.fetch("with") == {"files" => "artifacts/*", "generate_release_notes" => false, "draft" => false, "prerelease" => false} },
              "release must publish only verified assets using the Node 24 publisher")
windows_build = jobs.fetch("build").fetch("steps").find { |step| step["name"] == "Build meshc (Windows)" }
assert_policy(windows_build["shell"] == "pwsh", "Windows build must explicitly run PowerShell")

RUBY

  require_text ".github/workflows/autonomous-cluster-proof.yml" "workflow_call:"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "schedule:"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/checkout@v7"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/cache/restore@v6"
  require_text ".github/workflows/autonomous-cluster-proof.yml" "uses: actions/cache/save@v6"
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
