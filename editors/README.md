# Editor support for Loi

All three integrations talk to `loi-lsp`, the standalone stdio language server
built by `cargo build` next to the `loi` compiler. Put `target/debug` (or
`target/release`) on the editor's `PATH`, or point the integration at the
absolute path of `loi-lsp`.

The server provides:

- diagnostics from `loi check`, including compiler suggestions;
- completion (semantic first, lexical fallback), hover, go to definition,
  references, signature help, prepare/rename and document symbols;
- semantic tokens, inlay hints, folding ranges, code lenses and call hierarchy;
- full-document formatting through `loi fmt`. Formatting is refused when the
  buffer does not parse, so a half-typed document is never erased.

`loi-lsp` caches buffers under a platform cache directory. Override it with
`LOI_LSP_CACHE_DIR`; the launcher also honors `XDG_CACHE_HOME`, `LOCALAPPDATA`
and `HOME`. `LOI_COMPILER` selects the compiler the server invokes and defaults
to the `loi` next to `loi-lsp`.

## VS Code

`editors/vscode-loi` contains syntax highlighting, snippets, file icons and the
language client. Install dependencies with `npm install` in that directory.

To use it in your normal VS Code (not just the Extension Development Host),
build a VSIX and install it, then reload the window:

```sh
cd editors/vscode-loi
npx --yes @vscode/vsce package --allow-missing-repository
code --install-extension loi-lsp-0.2.0.vsix --force
```

The VSIX bundles `node_modules`; without it the extension fails to activate
with `Cannot find module 'vscode-languageclient/node'`. After installing, run
**Developer: Reload Window** in the Command Palette so the extension activates.

Press F5 in that directory to launch an Extension Development Host instead.
Settings: `loi.lsp.command`, `loi.compiler` and `loi.lsp.cacheDir`.

A bare `loi-lsp` does not require an absolute path: the extension searches
`PATH`, `target/debug`/`target/release` of each workspace folder and its parents,
and `$CARGO_HOME/bin`/`~/.cargo/bin`. That covers VS Code started from the Start
menu (whose `PATH` differs from a shell) and checkouts opened from a
subdirectory.

## Neovim

Add the directory to `runtimepath` so the syntax file loads, then require the
setup script:

```lua
vim.opt.runtimepath:append("/absolute/path/to/loi/editors/nvim")
dofile("/absolute/path/to/loi/editors/nvim/loi.lua")
```

Neovim 0.11+ uses the built-in `vim.lsp.config` API; older releases fall back to
`nvim-lspconfig`. Optional globals: `vim.g.loi_lsp_cmd`,
`vim.g.loi_lsp_root_markers` (default `build.loi`, `loi.zon`, `.git`),
`vim.g.loi_lsp_keymaps = false` and `vim.g.loi_lsp_autocomplete = true`.

## Emacs

Load `editors/emacs-loi.el`, then `M-x eglot` in a `.loi` buffer (Emacs 29+) or
enable `lsp-mode`. Set `loi-lsp-command` to a list such as
`("/absolute/path/to/loi-lsp")` when the binary is not on `exec-path`.
