# Loi for Visual Studio Code

Syntax highlighting, snippets, file icon and an LSP client for the Loi language
server. Build the compiler first (`cargo build`), then either put `target/debug`
on `PATH` or set `loi.lsp.command` to the absolute path of `loi-lsp`.

## Features

- Diagnostics as you type, from `loi check`, with compiler suggestions in the
  Problems panel; warnings use severity 2.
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

Press F5 in this directory to launch an Extension Development Host. Keep
`extension.js` build-free CommonJS; `npm install` installs `vscode-languageclient`.
