# Loi for Visual Studio Code

Syntax highlighting, snippets, file icon, an LSP client for the Loi language
server and compiler tasks. Build the compiler first (`cargo build`), then
either put `target/debug` on `PATH` or set `loi.lsp.command` to the absolute
path of `loi-lsp`.

The extension follows the Goose VS Code client: the language server is primary,
and the compiler is the safety net. If `loi-lsp` cannot start, saved files are
checked with `loi check --error-format json` so diagnostics remain available.

## Features

- Diagnostics as you type, from `loi check`, with compiler suggestions in the
  Problems panel; warnings use severity 2.
- Format the whole document with `loi fmt`. A document that does not parse is
  left untouched instead of being replaced by an empty edit.
- Completion, hover, go to definition, references, prepare/rename, document
  symbols, semantic highlighting, inlay hints, folding ranges and signature
  help through `loi semantic-info` / `loi lsp-info`. Completion covers module
  exports, locals, shape fields after `.`, mark/choice variants, `len` on slices,
  type names after `:` and, at the start of a call argument, the callee's
  remaining parameters with their direction and type (`<- v: f64`).
- Code lenses above each flow with its reference count. Clicking one opens the
  Show References picker (`loi.showReferences` is handled by this extension).
- Call hierarchy: incoming and outgoing calls, resolved from the current
  editor buffer.
- A status-bar item shows the current error/warning count and opens Problems.
  In fallback mode it shows the last compiler check, marked `(stale)` after an
  edit until the next save.
- Commands: **Loi: Check Program**, **Loi: Build Executable**, **Loi: Generate
  C**, **Loi: Show Output**, **Loi: Restart Language Server**. A build button
  also appears in the editor title.
- Tasks of type `loi` (`check`, `build`, `gen`) in `tasks.json`, with a `$loi`
  problem matcher that reads `file:line:column: message`.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `loi.lsp.command` | `loi-lsp` | Server binary; absolute paths, `${workspaceFolder}`, directories and PATH lookup are supported. |
| `loi.compiler` | `loi` | Compiler passed to the server as `LOI_COMPILER` and used by the tasks. |
| `loi.lsp.cacheDir` | system temp | Directory for cached editor buffers. |
| `loi.entryFile` | current file | Program checked/built when editing imported modules. |
| `loi.stdlibPath` | compiler default | Extra import root passed as `--stdlib-dir`. |
| `loi.useLanguageServer` | `true` | Start `loi-lsp`; when off or unavailable, use check-on-save. |
| `loi.checkOnSave` | `true` | In fallback mode, check saved files on open and save. |
| `loi.checkTimeout` | `15000` | Maximum time for a background check, in milliseconds. |

## Install in VS Code

```sh
npm install
npx --yes @vscode/vsce package --allow-missing-repository
code --install-extension loi-lsp-0.3.0.vsix --force
```

Then run **Developer: Reload Window**. The VSIX must include `node_modules`
(do not pass `--no-dependencies`); otherwise activation fails with
`Cannot find module 'vscode-languageclient/node'`.

Press F5 in this directory to launch an Extension Development Host instead. Keep
`extension.js` build-free CommonJS; `npm install` installs `vscode-languageclient`.

## Finding the binaries

With the default `loi-lsp` setting the extension looks, in order, at:

1. `PATH`, honoring Windows `PATHEXT` and quoted entries;
2. `target/debug` and `target/release` of every workspace folder **and its
   parent directories** (so opening a subdirectory of a checkout works);
3. `$CARGO_HOME/bin` and `~/.cargo/bin`.

The same discovery applies to `loi.compiler`. `loi.lsp.command` still accepts
absolute paths, `${workspaceFolder}` and directories.

## Troubleshooting

- **No highlighting:** the extension is not installed or the window was not
  reloaded; check `code --list-extensions | grep loi`.
- **"Loi: no server":** `loi-lsp` is not on VS Code's `PATH`. Set
  `loi.lsp.command` to the absolute path of `loi-lsp` (for example
  `/path/to/loi/target/debug/loi-lsp`).
- **Server output:** Command Palette → **Loi: Show Output**.
- **Compiler not found in fallback mode:** set `loi.compiler` to the absolute
  path of `target/debug/loi`.
