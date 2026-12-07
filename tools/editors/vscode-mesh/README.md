# Mesh Language

[![VS Code Marketplace Version](https://img.shields.io/visual-studio-marketplace/v/OpenWorthTechnologies.mesh-lang)](https://marketplace.visualstudio.com/items?itemName=OpenWorthTechnologies.mesh-lang)
[![VS Code Marketplace Installs](https://img.shields.io/visual-studio-marketplace/i/OpenWorthTechnologies.mesh-lang)](https://marketplace.visualstudio.com/items?itemName=OpenWorthTechnologies.mesh-lang)

Language support for [Mesh](https://meshlang.dev), with syntax highlighting and the compiler's built-in language server.

VS Code is a **first-class** editor host in the public Mesh tooling contract. See the [developer tools guide](https://meshlang.dev/docs/tooling/).

## Features

- TextMate highlighting for `.mpl` programs, embedded `logic do` blocks, and standalone `.law` files.
- Line and nested-block comment commands, bracket matching, auto-closing pairs, and indentation and folding for multiline `do`/`end` blocks.
- Automatic `meshc lsp` startup for `.mpl` programs, with diagnostics, quick fixes, hover, same-file go-to-definition, completion, document symbols, formatting, and signature help.

Standalone `.law` files use language ID `mesh-law` and attach the LSP, including unsaved law buffers. The server checks written law syntax. A bounded project pass can also discover, bind, and check supported plain standalone laws with the native checker. The editor reports partial coverage. Run `meshc verify .` for authoritative results.

Highlighting is lexical. The TextMate grammar is shared with the documentation site and covers the compiler's keywords and visible punctuation, Unicode identifiers, strings and interpolation, regular expressions, decorators, declarations, patterns, and proof syntax. It recognizes qualified calls without a fixed API name list.

The grammar cannot resolve symbol identity. Some declarations that look like constructor patterns or closures retain their ordinary identifier or constructor scope. An unterminated multiline token can affect highlighting through the end of the file. Use compiler diagnostics to locate the error. Mesh does not ship a Tree-sitter grammar or an LSP semantic-tokens provider.

## Installation

Install the [Mesh toolchain](https://meshlang.dev/docs/tooling/#install-the-cli-tools) first. The public installers provide both `meshc` and `meshpkg`:

**macOS and Linux**

```sh
sh -c 'script=$(curl -fsSL https://meshlang.dev/install.sh) && test -n "$script" && sh -c "$script" mesh-install "$@"' --
```

**Windows x86_64 (PowerShell)**

```powershell
& ([scriptblock]::Create((irm -UseBasicParsing -ErrorAction Stop https://meshlang.dev/install.ps1)))
```

Verify the installed binaries with `meshc --version` and `meshpkg --version`. Install [Mesh Language from the VS Code Marketplace](https://marketplace.visualstudio.com/items?itemName=OpenWorthTechnologies.mesh-lang), then open a Mesh source file.

### Build from source

With Node.js and npm installed, run from the repository root:

```sh
cd tools/editors/vscode-mesh
npm install
npm run compile
npm run package
```

The package step produces `dist/mesh-lang-<version>.vsix` in the extension directory. With the VS Code `code` command on `PATH`, you can also rebuild and install the VSIX into your local profile:

```sh
npm run install-local
```

## Extension settings

The extension uses VS Code 1.75 or later and starts `meshc lsp`. Set `mesh.lsp.path` to an absolute path to override discovery. With its default value (`meshc`), the extension searches each workspace folder's `target/debug/meshc` then `target/release/meshc`, followed by:

- `~/.mesh/bin/meshc`
- `/usr/local/bin/meshc`
- `/opt/homebrew/bin/meshc`
- `meshc` on `PATH`

If startup fails, select **Configure Path**, choose a working compiler, and reload the window. The **Mesh Language** output channel shows which compiler the extension selected.

## Verification

With the extension's npm dependencies and a repo-local `target/debug/meshc` built, run this from the extension directory:

```sh
npm run test:smoke
```

The Extension Development Host smoke checks diagnostics, hover, same-file go-to-definition inside backend-shaped project code, and a manifest-first override-entry fixture rooted by `mesh.toml` + `lib/start.mpl`. Logs are under `.tmp/m036-s03/vscode-smoke/` at the repository root.

The full repo verifier also runs the docs build, VSIX packaging checks, and Neovim smoke. On the proof host with its dependencies and repo-local Neovim binary at `.tmp/m036-s02/vendor/nvim-macos-arm64/bin/nvim`, run from the repository root:

```bash
bash scripts/verify-m036-s03.sh
```

See [CHANGELOG.md](CHANGELOG.md) for release notes.
