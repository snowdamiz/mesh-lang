# mesh.nvim

Mesh syntax highlighting and native LSP integration for **Neovim 0.11+**. No plugin manager or `nvim-lspconfig` is required.

Together with VS Code, Neovim is a **first-class** editor host in the public Mesh tooling contract. See the [developer tools guide](https://meshlang.dev/docs/tooling/).

- `.mpl` files use `filetype=mesh` with syntax highlighting and native `meshc lsp` integration.
- `.law` files use `filetype=meshlaw` with law and proof highlighting but no LSP. Run `meshc verify .` for law diagnostics.
- The native LSP starts automatically and discovers the project-local or installed compiler.

## Install

Install the [Mesh toolchain](https://meshlang.dev/docs/tooling/#install-the-cli-tools), then place this directory on an active `packpath` as `pack/*/start/mesh-nvim`.

```bash
mkdir -p "${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/pack/mesh/start"
ln -s \
  "/absolute/path/to/mesh-lang/tools/editors/neovim-mesh" \
  "${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/pack/mesh/start/mesh-nvim"
```

Open a `.mpl` file. Run `:lua =vim.lsp.get_clients({bufnr = 0})` to check that the native Mesh LSP is attached.

## Compiler discovery

Override compiler discovery using either:

```lua
vim.g.mesh_lsp_path = '/absolute/path/to/meshc'
```

```lua
require('mesh').setup({ lsp_path = '/absolute/path/to/meshc' })
```

If both are set, `setup` takes precedence. An invalid override fails rather than falling back.

Without an override, the search walks ancestors of the workspace root, buffer path, and working directory in that order. In each directory it checks `target/debug/meshc` then `target/release/meshc`. Next it checks `~/.mesh/bin/meshc`, `/usr/local/bin/meshc`, `/opt/homebrew/bin/meshc`, and finally `PATH`. An existing non-executable candidate stops discovery with an error.

Root detection is separate from binary discovery:

- The workspace root prefers `mesh.toml`.
- It then falls back to root `main.mpl`.
- It then falls back to `.git`.
- Without any marker, the LSP attaches in single-file mode (`root_dir = nil`).

## Syntax highlighting

The classic Vim grammar is separate from the TextMate grammar used by VS Code and the documentation site. Both are tested against compiler-derived keyword and visible punctuation probes and shared fixtures. The Vim grammar covers declarations, module paths, built-in types, `@cluster` and `@native`, ORM and supervisor forms, patterns, regular expressions, nested comments, string interpolation, embedded logic, and proof tactics.

No Tree-sitter grammar. No semantic highlighting. The compiler's LSP does not advertise a semantic-tokens provider. Vim regular expressions approximate the compiler's Unicode identifier rules, so malformed non-ASCII names may still be highlighted as identifiers. Some declarations that overlap closure or constructor patterns retain their ordinary identifier or constructor highlight. An unterminated multiline token can affect highlighting through the end of the buffer.

## Verification

From the repository root, use the Neovim verifier with a Neovim 0.11+ executable:

```bash
NEOVIM_BIN="${NEOVIM_BIN:-nvim}" bash scripts/verify-m036-s02.sh
```

It checks the shared interpolation corpus, `scripts/fixtures/cluster-decorators.mpl`, compiler-derived token probes, and law highlighting. It also runs the upstream LSP tests and checks native attachment in a backend-shaped manifest-rooted fixture, a manifest-first override-entry fixture, and single-file mode.

For a narrower run, pass `syntax`, `lsp`, or `neovim` to the same script. Logs are under `.tmp/m036-s02/`.

The full docs and editor verifier also checks VS Code. On the proof host with dependencies and Neovim at `.tmp/m036-s02/vendor/nvim-macos-arm64/bin/nvim`, run:

```bash
bash scripts/verify-m036-s03.sh
```
