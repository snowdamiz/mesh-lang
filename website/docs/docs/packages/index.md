---
title: Packages and Registry
description: Declare, resolve, install, publish, and use Mesh packages, including the shipped Borsh, Anchor, and Solana packages.
---

# Packages and Registry

Declare registry, git, and local dependencies in `mesh.toml`. Run `meshc deps`
for git and path dependencies and `meshpkg install` for registry packages.
Both preserve the other's entries in `mesh.lock`. Commit the lockfile to
record the resolved sources. `meshc build` does not fetch missing packages.

## Declare dependencies

Registry packages use exact versions:

```toml
[package]
name = "my_app"
version = "0.1.0"

[dependencies]
"your-login/json-tools" = "1.2.0"
local_rules = { path = "../local-rules" }
remote_rules = { git = "https://github.com/example/remote-rules.git", tag = "v1.4.0" }
```

Quote registry names because they contain `/`. Use exact versions, not ranges
such as `"^1.2"` or `">=1"`. The table form `{ version = "1.2.0" }` is equivalent
to `"1.2.0"`.

Git dependencies accept one of:

```toml
by_commit = { git = "https://github.com/example/lib.git", rev = "full-commit-id" }
by_tag = { git = "https://github.com/example/lib.git", tag = "v1.0.0" }
by_branch = { git = "https://github.com/example/lib.git", branch = "main" }
```

`rev` must be a hex commit ID. Omitting all three uses the remote's default
branch. Use an immutable `rev` for releases. Branches can move between
resolutions even though the lockfile pins the checkout.

## Install and lock

Install every registry dependency declared in the manifest:

```bash
meshpkg install
```

The installer reads exact versions from `mesh.toml`. It reuses matching
checksums from `mesh.lock` or fetches them from the registry, verifies each
download with SHA-256, and updates the lockfile. Packages go in
`.mesh/packages/<name>@<version>/`, replacing other installed versions of the
same package.

To inspect the latest release of one package:

```bash
meshpkg install your-login/json-tools
```

A named install downloads and pins the latest version in `mesh.lock` without editing
`mesh.toml`. Add the printed dependency declaration yourself. An unnamed
install rewrites registry lock entries from the manifest. There is no
`name@version` form. Declare an exact version in `mesh.toml` instead.

`meshc build` compiles every package installed under `.mesh/packages`,
declared or not, so remove a package's directory to stop using it.

Resolve git and path dependencies separately:

```bash
meshc deps
```

`meshc deps` checks git dependencies out into `.mesh/deps/<name>/` for the
compiler to treat as path dependencies. Both commands default to the current
project. Rerun them after changing dependencies.

## Search and browse

Search package names and descriptions:

```bash
meshpkg search json
```

Search returns the latest version of each match in a `NAME`, `VERSION`,
`DESCRIPTION` table. Browse metadata, version history, checksums, and download
counts at [packages.meshlang.dev](https://packages.meshlang.dev).

Every registry-aware command can target another compatible registry:

```bash
meshpkg search json --registry https://registry.example.com
meshpkg install --registry https://registry.example.com
meshpkg publish --registry https://registry.example.com
```

Add global `--json` for machine-readable output without spinners or color:

```bash
meshpkg --json search json
meshpkg --json install
```

See [Developer Tools](/docs/tooling/#searching) for each
command's JSON shape.

## Publish a package

Open [packages.meshlang.dev/publish](https://packages.meshlang.dev/publish),
sign in with GitHub, and copy the generated publish token:

```bash
meshpkg login --token <your-token>
```

Omit `--token` to enter it on standard input. Credentials live in
`~/.mesh/credentials`, readable only by their owner. `meshpkg publish` sends
the token to the selected registry. Use `--registry` only with a trusted registry.

The package name must be scoped to the authenticated GitHub login:

```toml
[package]
name = "your-login/your-package"
version = "1.0.0"
description = "What the package does"
license = "MIT"
```

Publish from the package root:

```bash
meshpkg publish
```

The client uploads a gzip-compressed tar archive with its SHA-256 and
manifest metadata. The registry verifies the digest and ownership scope before listing the version.

Publishing rules:

- Versions are immutable. Bump the version before republishing.
- The upload limit is 50 MiB.
- The archive includes `mesh.toml` and visible `.mpl` modules at their
  package-relative paths.
- Hidden paths, Mesh sources under top-level `tests/`, `*.test.mpl` files,
  and `*.test-support.mpl` fragments are excluded. However,
  [law discovery](/docs/laws-and-proofs/#choose-which-laws-to-check) includes
  selected `.law` files even under `tests/`. Explicit law roots retain their
  paths even when empty.
- Visible symbolic links are rejected.
- Declared native binding files and static libraries are included and
  rechecked before upload. They cannot live under top-level `tests/` or
  traverse symbolic-link components.
- `meshpkg publish` excludes `README.md`. Keep API guidance and examples in
  public source documentation too.

## Package modules

Package source paths become Mesh module names. For example:

```mesh
from Anchor.Validator import discriminator
from Solana.Read import pubkey
from Solana.Tx import compile_message_v0
```

Only `pub` declarations are importable. Set an alternate application entrypoint
with `[package].entrypoint`. Reusable libraries normally expose modules without
defining the consuming application's entrypoint.

## Shipped package: `mesh-borsh`

`mesh-borsh` is a bounded native Borsh reader and writer. The repository ships
its source, not a portable binary. Build and declare a checksummed ABI 1 static
library for the exact host. See [Native Packages](/docs/native-packages/).

Import its binding module with:

```mesh
from Bindings.Borsh import reader, read_u64, read_bool, finish_reader
from Bindings.Borsh import writer, write_u64, write_bool, finish_writer
```

Reader API groups:

- lifecycle: `reader`, `remaining`, `finish_reader`, `close_reader`;
- signed integers: `read_i8`, `read_i16`, `read_i32`, `read_i64`, `read_i128`;
- unsigned integers: `read_u8`, `read_u16`, `read_u32`, `read_u64`,
  `read_u128`;
- values: `read_bool`, `read_fixed`, `read_len`, `read_vec`, `read_string`,
  `read_option_tag`.

Writer API groups:

- lifecycle: `writer`, `finish_writer`, `close_writer`;
- signed integers: `write_i8`, `write_i16`, `write_i32`, `write_i64`,
  `write_i128`;
- unsigned integers: `write_u8`, `write_u16`, `write_u32`, `write_u64`,
  `write_u128`;
- values: `write_bool`, `write_fixed`, `write_len`, `write_vec`,
  `write_string`, `write_option_tag`.

Readers copy input, enforce the supplied collection limit, and reject unexpected EOF,
invalid booleans, invalid UTF-8, oversized collections, and trailing bytes.
Writers enforce the supplied output limit. On success call `finish_reader` or
`finish_writer`. On error, abandon the handle with its idempotent close
function.

## Shipped package: `mesh-anchor` 0.1

`mesh-anchor` is a pure Mesh validator for Anchor account envelopes:

```mesh
from Anchor.Validator import AccountLayout, account_payload, discriminator, versioned_payload
```

- `discriminator(account_name)` returns the first eight bytes of
  `sha256("account:<AccountName>")`.
- `account_payload(data, actual_owner, expected_owner, account_name)` validates
  both 32-byte owners and the discriminator, then returns the payload without
  the discriminator.
- `AccountLayout` specifies the expected account name, version offset, version byte, and
  minimum payload length.
- `versioned_payload(data, actual_owner, expected_owner, layout)` checks the
  owners, discriminator, bounded layout, and version. Its payload retains the version byte.

Decode fields with an IDL-generated mapper, handwritten Mesh, or `mesh-borsh`.
Keep the program ID, account name, version, and field order explicit.

## Shipped package: `mesh-solana` 0.2

`mesh-solana` provides typed, bounded Solana reads, subscriptions, instruction
inspection, message construction, and unsigned simulation.

### `Solana.Read`

Core value types:

- `Pubkey`, `Signature`, and `Hash` with canonical base58 parsing and string
  conversion;
- `Slot`, `BlockHeight`, `EpochInfo`, and `LatestBlockhash`;
- `RpcRequest` and `RpcResponse`;
- `AccountInfo`, `AccountsAtSlot`, `TokenAccount`, `Mint`, and
  `StakePoolState`;
- `ProgramAccountFilter`, `AccountNotification`, and `SlotNotification`.

Value constructors and accessors:

- `pubkey`, `signature`, and `hash_value`;
- `pubkey_string`, `signature_string`, and `hash_string`;
- `pubkey_equal`;
- `slot` and `block_height`.

Request builders and response decoders:

- generic: `rpc_request`, `rpc_request_json`, `rpc_response`, `rpc_send`;
- reads: `get_account_info_request`, `get_multiple_accounts_request`,
  `get_slot_request`, `get_block_height_request`, `get_epoch_info_request`,
  `get_latest_blockhash_request`, `program_accounts_request`;
- filters: `memcmp_filter`, `data_size_filter`, `filters_json`;
- response decoding: `account_info`, `multiple_accounts_from_response`,
  `slot_from_response`, `block_height_from_response`,
  `epoch_info_from_response`, `latest_blockhash_from_response`;
- subscriptions: `account_subscribe_request`, `program_subscribe_request`,
  `slot_subscribe_request`, `send_account_subscription`,
  `send_program_subscription`, `send_slot_subscription`,
  `account_notification`, and `slot_notification`.

SPL and JitoSOL helpers:

- program/address constants: `spl_token_program`, `spl_stake_pool_program`,
  `jitosol_stake_pool`, `jitosol_mint`;
- bounded account decoders: `token_account`, `mint`, `stake_pool`;
- `jitosol_nav`, which validates the deployed pool and mint, owner programs,
  mint supply, nine-decimal configuration, and current epoch before using
  checked `U128` arithmetic.

### `Solana.Tx`

Transaction types:

- `AccountMeta`, `Instruction`, `CompiledInstruction`, and `MessageHeader`;
- `LegacyMessage`, `AddressTableLookup`, and `MessageV0`;
- `JupiterInstructionSet` and `SimulationResult`.

Instruction builders:

- `compute_unit_limit_instruction`;
- `compute_unit_price_instruction`;
- `transfer_checked_instruction`;
- `create_associated_token_idempotent_instruction`.

Message and simulation API:

- `compile_legacy_message` and `serialize_legacy_message`;
- `compile_message_v0` and `serialize_message_v0`, including resolved address
  table lookups;
- `serialize_unsigned_legacy_transaction` and
  `serialize_unsigned_v0_transaction`;
- `simulate_transaction_request` and `simulation_result`.

Jupiter ingestion and reporting:

- `instruction_from_jupiter_json`;
- `jupiter_instruction_set_from_json` and `jupiter_instructions`;
- `instruction_report_json`;
- `legacy_message_report_json` and `message_v0_report_json`;
- `jupiter_instruction_set_report_json`.

The package enforces Solana's 1,232-byte transaction limit and bounds
simulation requests and responses. It constructs zero-signature envelopes
for simulation without enabling signature verification. It does not hold secrets,
sign messages, or submit transactions. Keep signer custody and submission
in separately reviewed code.

## Reproducible package workflow

For an application using all dependency sources:

```bash
meshc deps
meshpkg install
meshc build .
./output
```

Review changes to `mesh.toml` and `mesh.lock`. A checksum verifies the
download against the immutable registry artifact, not the package's safety.
