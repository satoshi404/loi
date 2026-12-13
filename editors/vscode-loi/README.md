# Loi for Visual Studio Code

Syntax highlighting, snippets, file icon and an LSP client for the Loi language
server. Build the compiler first (`cargo build`), then either put `target/debug`
on `PATH` or set `loi.lsp.command` to the absolute path of `loi-lsp`.

## Features

- Diagnostics as you type, from `loi check`, with compiler suggestions in the
  Problems panel; warnings use severity 2.
- Format the whole document with `loi fmt`. A document that does not parse is
  left untouched instead of being replaced by an empty edit.
- Completion, hover, go to definition, references, prepare/rename, document
  symbols, semantic highlighting, inlay hints, folding ranges and signature
  help through `loi semantic-info` / `loi lsp-info`.
- Code lenses above each flow with its reference count. Clicking one opens the
  Show References picker (`loi.showReferences` is handled by this extension).
- Call hierarchy: incoming and outgoing calls, resolved from the current
  editor buffer.
- A status-bar item shows the current error/warning count and opens Problems;
  the Command Palette has **Loi: Restart Language Server** and **Loi: Show
  Language Server Output**.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `loi.lsp.command` | `loi-lsp` | Server binary; absolute paths, `${workspaceFolder}` and PATH lookup are supported. |
| `loi.compiler` | `loi` | Compiler passed to the server as `LOI_COMPILER`. |
| `loi.lsp.cacheDir` | system temp | Directory for cached editor buffers. |

## Install in VS Code

```sh
npm install
npx --yes @vscode/vsce package --allow-missing-repository
code --install-extension loi-lsp-0.2.0.vsix --force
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
- **Server output:** Command Palette → **Loi: Show Language Server Output**.
