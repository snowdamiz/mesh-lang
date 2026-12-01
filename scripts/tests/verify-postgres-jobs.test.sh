#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
scratch="$(mktemp -d "$root/.verify-postgres-jobs-test.XXXXXX")"
trap 'rm -rf -- "$scratch"' EXIT
mkdir -p "$scratch/bin" "$scratch/scripts"
cp "$root/scripts/verify-postgres-jobs.sh" "$scratch/scripts/"
export JOBS_TEST_LOG="$scratch/commands"
unset MESH_TEST_DATABASE_URL PG_BIN_DIR

cat >"$scratch/bin/stub" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
case "${0##*/}" in
  cargo)
    echo "cargo $*" >>"$JOBS_TEST_LOG"
    if [[ "$*" == *"--test postgres_compatibility"* ]]; then
      [[ "$MESH_TEST_POSTGRES_VERSION" == "$TEST_VERSION" ]]
    fi
    [[ -n "$MESH_JOBS_TEST_PG_URL" ]]
    ;;
  python3)
    case "$1" in
      -c) echo stub-ca.crt ;;
      -B) echo "python3 -B $2" >>"$JOBS_TEST_LOG" ;;
      scripts/fixtures/*) echo "python3 $1" >>"$JOBS_TEST_LOG" ;;
      *) echo "python3 $*" >>"$JOBS_TEST_LOG" ;;
    esac
    ;;
  initdb) mkdir -p "$2" ;;
  pg_ctl) [[ "$*" != *status ]] ;;
  createdb) ;;
  psql)
    if [[ "$*" == *"SHOW server_version"* ]]; then
      echo "$TEST_VERSION"
    else
      echo stub-role-password
    fi
    ;;
  openssl)
    if [[ "$1" == rand ]]; then
      echo stub-password
    else
      while (( $# )); do
        case "$1" in
          -keyout|-out) touch "$2"; shift ;;
        esac
        shift
      done
    fi
    ;;
  *) exit 99 ;;
esac
STUB
chmod +x "$scratch/bin/stub"
for command in cargo python3 initdb pg_ctl createdb psql openssl; do
  ln -s stub "$scratch/bin/$command"
done
cat >"$scratch/scripts/verify-jobs-roles.sh" <<'STUB'
#!/usr/bin/env bash
set -eu
[[ "$MESH_JOBS_DISPOSABLE_ROLE_PROOF" == 1 && -n "$MESH_JOBS_TEST_ROLE_PASSWORD" ]]
echo "role proof" >>"$JOBS_TEST_LOG"
STUB
export PATH="$scratch/bin:$PATH" PG_BIN_DIR="$scratch/bin"
script="$scratch/scripts/verify-postgres-jobs.sh"

expect() {
  local expected="$1"
  shift
  : >"$JOBS_TEST_LOG"
  bash "$script" "$@" >"$scratch/output" 2>&1 || {
    cat "$scratch/output" >&2
    return 1
  }
  diff -u <(printf '%s\n' "$expected") "$JOBS_TEST_LOG"
}

reject() {
  local result=0
  : >"$JOBS_TEST_LOG"
  bash "$script" "$@" >"$scratch/output" 2>&1 || result=$?
  [[ "$result" == 2 && ! -s "$JOBS_TEST_LOG" ]] || {
    printf 'Expected usage failure without proofs: %s\n' "$*" >&2
    return 1
  }
}

parity=$'python3 scripts/jobs-parity.py --self-check\npython3 -m unittest discover -s scripts/tests -p test_jobs_parity_fault.py'
build='cargo build --locked -p meshc -p mesh-rt'
compatibility=$'cargo test --locked -p mesh-rt --test postgres_compatibility -- --ignored --nocapture\ncargo test --locked -p meshc --test e2e_pg_conn_ownership --test e2e_db_values --test e2e_migrate -- --ignored --test-threads=1'
full_libs=$'cargo test --locked -p mesh-rt --lib db::pg::tests\ncargo test --locked -p mesh-rt --lib jobs:: -- --include-ignored --test-threads=1'
live_libs='cargo test --locked -p mesh-rt --lib jobs:: -- --ignored --test-threads=1'
e2e='cargo test --locked -p meshc --test e2e_durable_jobs -- --nocapture'
fixtures=$'python3 -B scripts/fixtures/jobs-claim-admission/prove.py\npython3 -B scripts/fixtures/jobs-set-based-enqueue/prove.py'

export TEST_VERSION=17.11
expect "$build
$full_libs
$e2e"
expect "$parity
$build
$full_libs
$e2e" --parity-driver-check
expect "$parity
role proof
$build
$compatibility
$full_libs
$e2e
$fixtures" --compatibility 17.11 --parity-driver-check --j6-roles

export TEST_VERSION=16.7
expect "$parity
$build
$compatibility
$full_libs
$e2e
$fixtures" --compatibility 16.7 --parity-driver-check
expect "role proof
$build
$compatibility
$live_libs
$e2e
$fixtures" --live-only --compatibility 16.7 --parity-driver-check --j6-roles
expect "$build
$compatibility
$live_libs
$e2e
$fixtures" --compatibility 16.7 --live-only
MESH_TEST_DATABASE_URL=postgres://stub.invalid/jobs expect "$build
$compatibility
$live_libs
$e2e" --compatibility 16.7 --live-only
expect 'python3 scripts/fixtures/jobs-effect-fence/prove.py' --effect-fence
expect 'python3 scripts/fixtures/jobs-effect-transaction/prove.py' --effect-transaction

reject --live-only
reject --live-only --parity-driver-check --j6-roles
reject --live-only --compatibility
reject --compatibility 17 --live-only
reject --compatibility 16.7 --live-only --live-only
for proof in --effect-transaction --effect-fence --effect-compiled; do
  reject "$proof" --live-only
  reject --compatibility 16.7 --live-only "$proof"
done

echo 'verify-postgres-jobs command contract passed'
