---
title: Environment Variables
description: Public environment variables meshc, meshpkg, the installers, and the Mesh runtime read, with accepted values, defaults, and effects.
---

# Environment Variables

Set these variables before starting Mesh tools or compiled programs. This
reference excludes application-defined variables read through `Env.get` and internal diagnostic toggles.

In the tables, **program** means the runtime of any executable built by
`meshc`. **Controller**, **gateway**, and **worker** refer to programs with
that role in `MESH_ROLES`.

Keep values marked **Secret** out of repositories and command lines. Load
them from owner-only files or a secret store. Prefer `--cookie-file` and
`--operator-key-file` where available.

## Compiler and tools

See [Laws and Proofs](/docs/laws-and-proofs/) for native verification and optional reference checker setup. Older compiler versions retain their original defaults.

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `NO_COLOR` | `meshc build`, `meshc migrate`, `meshc test`, test binaries | Any value, even empty | Unset | Disables color in diagnostics and test output, as do non-terminal output, `--no-color`, and `--json`. See [Test Runner](/docs/tooling/#test-runner). |
| `MESH_DIAGNOSTICS` | Compiled programs, test binaries | `json` | Unset: human-readable diagnostics | Writes runtime diagnostics (`R` and `T` codes) as JSON lines to standard error. `meshc test` sets it for test binaries. |
| `MESH_RT_LIB_PATH` | `meshc` commands that link a program | Path to `libmesh_rt.a` (`mesh_rt.lib` on Windows MSVC) | Installed `lib/` (`~/.mesh/lib`), then Cargo target directory | Overrides the runtime library. The filename must match the target's runtime name. An empty value is an error. |
| `MESH_TEST_RT_LIB_PATH` | `meshc test` | Path to `libmesh_test_rt.a` (`mesh_test_rt.lib`) | Same search | Overrides the test runtime library. |
| `CARGO_TARGET_DIR` | `meshc` | Directory | First `target/` found walking up from the `meshc` executable | Source-checkout runtime search root for `debug/` and `release/` (under `<triple>/` for `--target`). |
| `LLVM_SYS_211_PREFIX` | Source builds; `meshc` on Windows MSVC | LLVM 21 install prefix | `clang` from `PATH` | Locates LLVM 21 for source builds. MSVC linking uses `<prefix>\bin\clang.exe` and fails if it is missing. See [Build from source](/docs/getting-started/#alternative-build-from-source). |
| `ANDROID_NDK_HOME`, `ANDROID_NDK_ROOT` | `meshc build --target *-linux-android` | Android NDK root | None | Required for Android targets. `ANDROID_NDK_HOME` wins. Uses API 26 `clang` in `toolchains/llvm/prebuilt/*/bin`. |
| `MESH_BUILD_TRACE_PATH` | `meshc` | File path | Unset: no trace | Writes JSON with the last build stage, target, runtime path, and error. |
| `MESH_VERIFY_BUILD_BACKEND` | Embedded proofs during `meshc build` and `meshc test` | `native`, `reference` | Unset: `native` | Selects the embedded proof gate. Use `reference` to retain the pinned Lean path; neither gate verifies standalone `.law` files automatically. For `meshc verify`, select the backend with `--backend` instead. |
| `MESH_VERIFY_Z3` | `meshc verify --backend reference` | Executable name or path | `z3` on `PATH` | Selects the trusted Z3 4.15.7 executable for reference automatic result laws. Native checking and `--list` do not require it. |
| `MESH_VERIFY_LEAN` | `meshc verify --backend reference`, embedded reference proofs during `meshc build` and `meshc test` | Executable name or path | `lean` on `PATH` | Selects the Lean 4.36.0 executable for reference proofs. Reference `--verdict` for authored proofs also requires `leanexport` and `con-leche` in the toolchain. Native checking does not require these tools. |
| `MESH_VERIFY_TIMEOUT_MS` | `meshc verify`, embedded proofs during `meshc build` and `meshc test` | Unsigned 32-bit integer (milliseconds) | `5000` for automatic result laws, `30000` for authored proofs | Sets the checker budget per result law or theorem group. `0` exhausts the budget immediately. |
| `DATABASE_URL` | `meshc migrate up`, `down`, `status` | PostgreSQL URL | None; required | **Secret.** Migration target database. Not required by `generate`. See [Database migrations](/docs/tooling/#database-migrations). |
| `HOME` | `meshc repl`, `meshpkg` | Directory | None | REPL history lives in `$HOME/.mesh_repl_history`. No `HOME` means no history, even on Windows. On macOS and Linux, `meshpkg` stores its token in `$HOME/.mesh/credentials`. |
| `HOME`, `USERPROFILE` | `meshc skills` | Absolute directory | Inherited | Account root for setup and refresh: `USERPROFILE` on Windows, `HOME` elsewhere. |

## Installers and updates

`meshc update` and `meshpkg update` forward the four `MESH_INSTALL_*`
variables to `install.sh` or `install.ps1`. See
[Install the CLI tools](/docs/tooling/#install-the-cli-tools).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_INSTALL_RELEASE_API_URL` | Installers | URL | GitHub's latest-release API for `hyperpush-org/mesh-lang` | Latest-version lookup when no version is specified. |
| `MESH_INSTALL_RELEASE_BASE_URL` | Installers | URL | `https://github.com/hyperpush-org/mesh-lang/releases/download` | Base URL for `v<version>/<archive>` and `v<version>/SHA256SUMS`. |
| `MESH_INSTALL_DOWNLOAD_TIMEOUT_SEC` | Installers, `meshc update`, `meshpkg update` | Positive integer (seconds) | `120` | Timeout per download. Invalid values use the default. |
| `MESH_INSTALL_STRICT_PROOF` | Installers | `1`, `true`, `yes`, `on` | Off | Missing `SHA256SUMS`, missing entries, and malformed checksums fail the install rather than warn. `install.sh` also accepts `TRUE`, `YES`, and `ON`. `install.ps1` ignores case. |
| `MESH_UPDATE_INSTALLER_URL` | `meshc update`, `meshpkg update` | URL | `https://meshlang.dev/install.sh` (`install.ps1` on Windows) | Downloads and executes whatever installer script this URL serves. |
| `HOME`, `USERPROFILE` | `install.sh`, `install.ps1` | Directory | None | Install root: `~/.mesh` for shell, `%USERPROFILE%\.mesh` for PowerShell. |
| `SHELL` | `install.sh` | Shell path | None | For `zsh`, adds the `PATH` line to `~/.zshenv`, creating the file if needed. zsh reads that file in every shell, including non-interactive ones. |
| `ZDOTDIR` | `install.sh` | Directory | Unset | Without a `~/.zshenv`, the zsh `PATH` line goes to `$ZDOTDIR/.zshenv` instead. |
| `NO_COLOR` | Installers | Any non-empty value | Unset | Turns off colored installer messages. |

## Cluster CLI and proofs

See [Cluster operator commands](/docs/tooling/#cluster-operator-commands) and
[Proof commands](/docs/tooling/#proof-commands).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_CLUSTER_COOKIE` | `meshc cluster` | Cookie keyring (see [Node bootstrap](#node-bootstrap)) | Required without `--cookie-file` | **Secret.** Authenticates the CLI. Blank values fail. |
| `MESH_OPERATOR_KEY` | `meshc cluster` mutations | Comma-separated keys; CLI signs with the first of at least 32 characters | Required without `--operator-key-file` | **Secret.** Signs `autoscale`, `scale`, `drain`, and `cancel-drain` requests. See [Credential rotation](/docs/cluster-operations/#credential-lifecycle-and-rolling-rotation). |
| `MESH_PROOF_TIME_SCALE` | `meshc proof` | Integer, clamped to 1–10 | 3 with up to 4 CPUs, 2 with 5–8, 1 above that | Proof deadline multiplier. Non-numeric values are ignored. |

For autonomous clusters, the CLI also uses the [TLS and signed identity
variables](#autonomous-identity-and-trust). Give it only the `operator` role.

## Node bootstrap

A program reads these on `Node.start_from_env()`. See
[Recommended Environment Bootstrap](/docs/distributed/#recommended-environment-bootstrap)
and the [clustered example](/docs/getting-started/clustered-example/).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_CLUSTER_COOKIE` | Program | Comma-separated keys; first signs, any verifies | Unset: standalone mode | **Secret.** Selects cluster mode. Every key must be at least 32 characters in autonomous mode or startup fails. |
| `MESH_DISCOVERY_SEED` | Program | DNS name | Required in cluster mode | Resolves every discovery interval. Connects to each address at `MESH_CLUSTER_PORT`. Blank values fail. |
| `MESH_CLUSTER_PORT` | Program | 1–65535 | `4370` | Listener and discovery dial port. Empty uses the default. Invalid values return a startup error. |
| `MESH_NODE_NAME` | Program | `name@host:port`, or `name@[ipv6]:port` | Derived; see below | Explicit identity. Port must equal `MESH_CLUSTER_PORT`. Invalid values return a startup error. |
| `MESH_NODE_HOST` | Program | Host name or IP address | System host name | Advertised host for derived names: `<hostname>@<MESH_NODE_HOST>:<port>`. |
| `MESH_DISCOVERY_INTERVAL_MS` | Program | Positive integer (ms) | `5000` | Seed resolution interval. Invalid values disable discovery with a message on stderr but do not stop startup. |
| `MESH_CONTINUITY_ROLE` | Program | `primary`, `standby` (any case) | `primary` | Continuity authority in a primary/standby pair. Other values return a startup error naming the value. |
| `MESH_CONTINUITY_PROMOTION_EPOCH` | Program | Non-negative integer | `0` | Starting promotion epoch. Invalid values return a startup error naming the value. |

The node name defaults to the system hostname with `MESH_NODE_HOST`.
`Node.start_from_env()` returns an error for invalid startup values above
or for `MESH_DISCOVERY_SEED`, `MESH_NODE_NAME`, or `MESH_NODE_HOST` set
without `MESH_CLUSTER_COOKIE`.

## Autonomous identity and trust

See [Autonomous Clusters](/docs/autonomous-clusters/) and
[Credential rotation](/docs/cluster-operations/#credential-lifecycle-and-rolling-rotation).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_CLUSTER_MODE` | Program, `meshc cluster` | `autonomous` (any case) | Unset: manual unless the manifest enables autonomous mode | Autonomous mode (by environment or manifest) requires mutual TLS, signed identity, and cookie keys of at least 32 characters. Enables readiness gates and controller consensus. |
| `MESH_AUTONOMOUS_MODE` | Program | `1`, `true`, `on` | Unset | Legacy alias for `MESH_CLUSTER_MODE=autonomous`. Prefer `MESH_CLUSTER_MODE`. |
| `MESH_CLUSTER_ID` | Program, `meshc cluster` | Non-empty string, at most 256 bytes on a controller | `mesh` for operator-control checks | Cluster identity. Stable IDs and signed claims use the `<cluster-id>/…` scope. Required for autonomous controller startup. |
| `MESH_STABLE_NODE_ID` | Program | `<cluster-id>/…`, at most 512 bytes on a controller | Required in autonomous mode; otherwise node name | Persistent identity. Must match the signed claim and controller voter entry, if applicable. Names the default continuity database. |
| `MESH_ROLES` | Program, `meshc cluster` | Comma-separated `controller`, `gateway`, `worker`, `operator` (any case) | `gateway,worker` | Node roles. `operator` is for CLI identities. |
| `MESH_CONTROLLER_VOTERS` | Program | Comma-separated voter entries (format below) | Required on a controller | Fixed voter set. Controller startup rejects malformed or duplicate entries, even counts above one, and omission of the controller itself. |
| `MESH_TLS_CA_DER_B64` | Program, `meshc cluster` | Comma-separated base64 DER certificates | None | Roots trusted for node mutual TLS. |
| `MESH_TLS_CERT_DER_B64` | Program, `meshc cluster` | Base64 DER certificate | None | This node's certificate. |
| `MESH_TLS_KEY_DER_B64` | Program, `meshc cluster` | Base64 PKCS#8 DER private key | None | **Secret.** Node private key. |
| `MESH_NODE_IDENTITY_ENVELOPE_B64` | Program, `meshc cluster` | Base64 signed identity envelope | None | Claim verified on each handshake: cluster, stable ID, advertised name, roles, expiry of at most 31 days. |
| `MESH_NODE_IDENTITY_VERIFY_KEYS_B64` | Program, `meshc cluster` | Comma-separated base64 Ed25519 public keys | None | Keys that verify peers' identity claims. |
| `MESH_CAPACITY_IDENTITY_SIGNING_KEY_DER_B64` | Controller (in-process Docker driver), `mesh-capacity-driver` | Base64 PKCS#8 Ed25519 private key | Required when worker template sets `MESH_CLUSTER_MODE=autonomous` | **Secret.** Signs 30-day identity envelopes for new workers. |
| `MESH_APPLICATION_ID` | Program | String | `mesh-application` | Scopes `Idempotency-Key` replay. Must match across the application's nodes. |

Each voter entry is `<stable-node-id>|<name@host:port>`, for example
`prod/controller/c1|c1@10.0.0.10:4370`. A single voter can become Ready
without peers.

Set all three `MESH_TLS_*` variables together. Partial or undecodable sets
fail startup. Manual mode uses an ephemeral certificate without them;
autonomous mode requires them. Also set `MESH_NODE_IDENTITY_ENVELOPE_B64`,
`MESH_NODE_IDENTITY_VERIFY_KEYS_B64`, and `MESH_CLUSTER_ID` together.
Autonomous mode requires all three. In manual mode, a partial set fails
every handshake.

## Readiness and lifecycle

`MESH_MIN_HEALTHY_PEERS` and `MESH_APPLICATION_READY` apply only in
autonomous mode. See
[Readiness and routing](/docs/autonomous-clusters/#readiness-and-routing).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_MIN_HEALTHY_PEERS` | Program | Non-negative integer | `1`; `0` on a single-voter controller | Stable protocol-two peer sessions required before Ready. Non-numeric values are ignored. |
| `MESH_APPLICATION_READY` | Program | `false` or `0` hold the gate closed | Ready | Blocks application readiness. |
| `MESH_NODE_STATE` | Program | `provisioning`, `joining`, `warming`, `draining`, `terminating`, `removed`, `failed` | Computed from readiness | Overrides reported lifecycle state and routing eligibility. Other values are ignored. Operator drain takes precedence. |
| `MESH_STARTUP_WORK_DELAY_MS` | Program | Positive integer (ms) | `2500` | Delay before dispatch of replicated runtime-owned startup work. Invalid values are ignored. |
| `MESH_DESIRED_CAPACITY` | Program | 0–65535 | Observed membership count | Reported desired capacity in operator snapshots without an operator override. Affects reporting only. |
| `MESH_OPERATOR_AUDIT_LOG` | Controller | File path | Unset: no file | One JSON line per operator control decision. Creates the file with mode `0600` and syncs every write. |

## Storage

See [PostgreSQL and SQLite have different jobs](/docs/autonomous-clusters/#postgresql-and-sqlite-have-different-jobs).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_CONTINUITY_DB` | Program | File path | Autonomous manifest's continuity `path`, else `$MESH_DATA_DIR/continuity-<hash>.db`. No store without autonomous manifest | Private SQLite continuity store. Overrides the manifest, including `durable_continuity = false`. Empty disables the store and blocks autonomous readiness. |
| `MESH_DATA_DIR` | Program | Directory | `.mesh` in the working directory | Default continuity database directory. |
| `MESH_CONSENSUS_DB` | Controller | File path | `/tmp/mesh-control-plane.redb` | Consensus log store. Use persistent storage. |
| `MESH_CONTINUITY_SNAPSHOT_CHUNK_BYTES` | Program | Integer from 128 to below 16 MiB | Manifest's `snapshot_chunk_bytes`, else 1 MiB | Replica snapshot transfer chunk size. Invalid values are ignored. |
| `MESH_CONTINUITY_DURABILITY` | Program | `degraded` (any case); any other value means strict | Manifest's `durability`, else strict | `degraded` allows execution below the replica acknowledgement threshold. Strict rejects the request. |

## Scheduler

All programs read these. Unset or unparsable values fall back to the embedded
autonomous manifest setting, then the listed default. See
[Scaling behavior](/docs/autonomous-clusters/#scaling-behavior).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_SCHEDULER_MIN_WORKERS` | Program | Positive integer | The number of CPUs | Scheduler threads active at startup. |
| `MESH_SCHEDULER_MAX_WORKERS` | Program | Positive integer | Minimum | Scheduler thread limit. Local autoscaling runs only when maximum exceeds minimum. |
| `MESH_SCHEDULER_TARGET_RUNNABLE` | Program | Positive number | `1.0` | Runnable actors per active worker that count as pressure. |
| `MESH_SCHEDULER_TARGET_QUEUE_WAIT_MS` | Program | Positive integer (ms) | `25` | Queue-wait target for scaling up. |
| `MESH_SCHEDULER_SCALE_UP_WINDOW_MS` | Program | Positive integer (ms) | `10000` | Sustained pressure before adding a worker. |
| `MESH_SCHEDULER_SCALE_DOWN_WINDOW_MS` | Program | Integer (ms) greater than the scale-up window | `300000` | Sustained low load before retiring a worker. |
| `MESH_SCHEDULER_COOLDOWN_MS` | Program | Integer (ms) | `30000` | Minimum time between changes. |

A zero worker bound or minimum above maximum silently fixes the scheduler
at one thread per CPU. Invalid targets or windows keep it at the minimum
and print
`mesh scheduler: local autoscaling configuration invalid; keeping minimum`.

## Admission and routing

Unset or unparsable values fall back to the embedded autonomous manifest,
then the listed defaults, without warning. See
[Readiness and routing](/docs/autonomous-clusters/#readiness-and-routing).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_MAX_QUEUED_PER_NODE` | Program | Positive integer | `512` | Queued connections before `503` with `Retry-After: 1`. Applies to every Mesh HTTP server. |
| `MESH_MAX_QUEUED_BYTES_PER_NODE` | Program | Positive integer (bytes; no unit suffix) | `67108864` (64 MiB) | Byte limit for the same queue. |
| `MESH_MAX_INFLIGHT_PER_NODE` | Program | Positive integer | `256` | Concurrent clustered requests on this node. |
| `MESH_MAX_CONTROL_INFLIGHT` | Program | Positive integer | `32` | Concurrent control-plane requests, admitted separately from application work. |
| `MESH_ROUTING_TARGET_INFLIGHT` | Program | Positive integer | `128` | In-flight requests that count as full load in pressure and routing. |
| `MESH_ROUTING_TARGET_QUEUE_WAIT_MS` | Program | Positive integer (ms) | `25` | Queue wait that counts as full load. |
| `MESH_LOAD_REPORT_INTERVAL_MS` | Program | Integer (ms), at least 25 | `500` | Load report send interval. |
| `MESH_LOAD_REPORT_TTL_MS` | Program | Positive integer (ms) | `2000` | Peer load report lifetime. Routing excludes nodes without fresh reports. Values at or below the report interval are raised to twice that interval. |
| `MESH_RETRY_BUDGET_PERCENT` | Program | 0–100 | `10` | Share of remote dispatches that may be retried. |
| `MESH_ADAPTIVE_ROUTING` | Program | `1`, `true`, `on` or `0`, `false`, `off` (any case) | On if enabled in manifest, else off | Enables or disables adaptive owner selection. |
| `MESH_CAPACITY_UNITS` | Program | 1–65535 | Active scheduler workers | Relative capacity used to weigh load when selecting an owner. |
| `MESH_MEMORY_PRESSURE` | Program | Non-negative number | `0` | A fixed memory-pressure component for load reports, where `1.0` means at target. |
| `MESH_FAILURE_DOMAIN` | Program | String of at most 256 bytes | Empty | Continuity replicas prefer nodes outside the owner's failure domain. |
| `MESH_PRESSURE_EWMA_ALPHA` | Program | Number, clamped to 0.01–1.0 | `0.2` | Smoothing factor for reported decision pressure. |

## Capacity drivers

Controllers read these when horizontal autoscaling is enabled. Missing or
invalid required values fail startup. See
[Capacity Drivers](/docs/capacity-drivers/).

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_CAPACITY_WORKER_ENV_ALLOWLIST` | Controller (Docker driver) | Comma-separated variable names | None | Copies named controller variables to all managed workers, skipping unset names. Pass values like `DATABASE_URL` without storing them in `mesh.toml`. Startup rejects names containing `=` or values containing newlines. |
| `MESH_CAPACITY_DOCKER_NETWORK` | Controller (Docker driver) | Network name | Manifest's `network` | Non-blank values override the Docker network. |
| `MESH_DOCKER_DRIVER_ENDPOINT` | Controller (Docker driver) | `host:port` | Unset: run the Docker CLI in process | External driver service for Docker operations. |
| `MESH_DOCKER_DRIVER_SERVER_NAME` | Controller | TLS server name | `docker-driver` | The name the service certificate must match. |
| `MESH_DOCKER_DRIVER_CLIENT_CERT_DER_B64` | Controller | Base64 DER certificate | None; required with an endpoint | The controller's client certificate. |
| `MESH_DOCKER_DRIVER_CLIENT_KEY_DER_B64` | Controller | Base64 PKCS#8 DER private key | None; required with an endpoint | **Secret.** The controller's client key. |
| `MESH_DOCKER_DRIVER_CA_DER_B64` | Controller, `mesh-capacity-driver` | Comma-separated base64 DER certificates | None; required | Roots for driver mutual TLS. |
| `MESH_DOCKER_DRIVER_SHARED_KEY` | Controller, `mesh-capacity-driver` | Comma-separated keys of at least 32 characters | None; required | **Secret.** Request HMAC: the first key signs, any key verifies. |
| `MESH_DOCKER_BINARY` | Controller (in-process Docker driver), `mesh-capacity-driver` | Path | `docker` | The Docker CLI to run. |
| `MESH_DOCKER_EXECUTION_PREFIX_JSON` | Controller (in-process Docker driver) | JSON array of strings | None | Arguments between Docker binary and each subcommand, such as `["--context", "workers"]`. Invalid JSON stops the controller. |
| `MESH_DOCKER_ENV_HOST_DIRECTORY`, `MESH_DOCKER_ENV_DRIVER_DIRECTORY` | Controller (in-process Docker driver) | Directories | Both `mesh-capacity-driver` in the system temporary directory | Mesh writes worker env files (mode `0600`) in the host directory. It passes the same files via the driver directory to `docker run --env-file`. Use when the Docker CLI sees a different filesystem. Set both or neither. |

### Driver service

The `mesh-capacity-driver` service exits 1 at startup for missing required
values or invalid values. It also reads
`MESH_DOCKER_DRIVER_CA_DER_B64`, `MESH_DOCKER_DRIVER_SHARED_KEY`,
`MESH_DOCKER_BINARY`, and `MESH_CAPACITY_IDENTITY_SIGNING_KEY_DER_B64` from the
tables above.

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_DOCKER_DRIVER_LISTEN` | `mesh-capacity-driver` | `host:port` | `0.0.0.0:7443` | Listen address. |
| `MESH_DOCKER_DRIVER_SERVER_CERT_DER_B64` | `mesh-capacity-driver` | Base64 DER certificate | None; required | The service certificate. |
| `MESH_DOCKER_DRIVER_SERVER_KEY_DER_B64` | `mesh-capacity-driver` | Base64 PKCS#8 DER private key | None; required | **Secret.** The service key. |
| `MESH_DOCKER_DRIVER_ALLOWED_CLUSTER` | `mesh-capacity-driver` | Cluster ID | None; required | Only cluster whose requests it accepts. |
| `MESH_DOCKER_DRIVER_ALLOWED_POOL` | `mesh-capacity-driver` | Pool name | None; required | Only pool it serves. |
| `MESH_DOCKER_DRIVER_ALLOWED_IMAGE` | `mesh-capacity-driver` | Image reference | None; required | Only image it runs. |
| `MESH_DOCKER_DRIVER_ALLOWED_NETWORK` | `mesh-capacity-driver` | Network name, or empty for none | None; required | Only network for worker attachment. |
| `MESH_DOCKER_DRIVER_ALLOWED_ENV_NAMES` | `mesh-capacity-driver` | Comma-separated unique names of letters, digits, and `_` | None; required | Exact environment name set for worker templates. |
| `MESH_DOCKER_DRIVER_FAULTS` | `mesh-capacity-driver` | Comma-separated `ensure_response_loss_once`, `docker_api_timeout_once`, `unhealthy_new_worker_once` | Unset | Fault injection for the release proof. Never set it in production. |

## Debugging

| Variable | Read by | Accepted values | Default | Effect |
| --- | --- | --- | --- | --- |
| `MESH_GROUPED_STEP` | `meshc build` | `0` | Unset (enabled at optimization level 2 or higher) | Disables worker-stack step lowering for untimed scalar grouped receive loops. See [Grouped actors](/docs/concurrency/#keep-communicating-actors-on-one-worker) to compare implementations. |
| `MESH_GC_STRESS` | Program | Any value, even `0` | Unset | Collects every actor heap at every opportunity to expose values the collector cannot see. Very slow. |

## Set by Mesh

These variables are for Mesh's child processes or internal use. Do not set
them yourself.

- `MESH_TEST_QUIET` and `MESH_TEST_COLOR`: set by `meshc test` for test binaries.
- `MESH_CAPACITY_OPERATION_ID` and `MESH_CONTROL_TERM`: set by the Process driver on the workers it starts.
- `MESH_MEMBERSHIP_GENERATION`: copied into load reports.
- `MESH_PROOF_*` (except `MESH_PROOF_TIME_SCALE`), `CARGO_INCREMENTAL`, and `RUST_TEST_THREADS`: set by `meshc proof` for the processes it runs.

Capacity drivers overwrite `MESH_ROLES` on managed workers with the manifest's
managed roles. The Docker driver sets `MESH_STABLE_NODE_ID` and, for worker
templates with `MESH_CLUSTER_MODE=autonomous`, `MESH_NODE_NAME` and a freshly
signed `MESH_NODE_IDENTITY_ENVELOPE_B64`.
