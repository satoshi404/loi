# Loi for Visual Studio Code

Syntax highlighting, theme-aware file icons, snippets, the Loi language server
client and compiler tasks. Build the compiler first (`cargo build`), then
either put `target/debug` on `PATH` or set `loi.compiler` to the absolute path
of `loi`.

The extension follows the Goose VS Code client: the compiler itself serves the
language server through `loi lsp`, and the client checks `<compiler> lsp
--probe` before starting it. The standalone `loi-lsp` binary stays supported
by setting `loi.lsp.command`. If the server cannot start, saved files are
checked with `loi check --error-format json` so diagnostics remain available.

The client is bundled into `dist/extension.js` with esbuild, like Goose's
extension, so the VSIX needs no runtime `node_modules`.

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
- A status-bar item shows the current error/warning count and opens Problems.
  In fallback mode it shows the last compiler check, marked `(stale)` after an
  edit until the next save.
- Commands: **Loi: Check Program**, **Loi: Build Executable**, **Loi: Generate
  C**, **Loi: Show Output**, **Loi: Restart Language Server**. A build button
  also appears in the editor title.
- Tasks of type `loi` (`check`, `build`, `gen`) in `tasks.json`, with a `$loi`
  problem matcher that reads `file:line:column: message`.
- Separate light and dark `.loi` file icons, following the Goose extension.

## Settings

| Setting | Default | Purpose |
|---|---|---|
| `loi.lsp.command` | empty | Language server executable. Empty runs `loi lsp` from `loi.compiler`; set it to a standalone `loi-lsp` binary or another server executable. |
| `loi.compiler` | `loi` | Compiler used for `loi lsp` and tasks; passed to the server as `LOI_COMPILER`. |
| `loi.lsp.cacheDir` | system temp | Directory for cached editor buffers and the compiled server. |
| `loi.entryFile` | current file | Program checked/built when editing imported modules. |
| `loi.stdlibPath` | compiler default | Extra import root passed as `--stdlib-dir` and `LOI_STDLIB_DIR`. |
| `loi.useLanguageServer` | `true` | Start `loi lsp`; when off or `--probe` fails, use check-on-save. |
| `loi.checkOnSave` | `true` | In fallback mode, check saved files on open and save. |
| `loi.checkTimeout` | `15000` | Maximum time for a background check, in milliseconds. |

## Install in VS Code

The prebuilt extension is `loi-lsp-2.1.0.vsix` in this directory:

```sh
code --install-extension editors/vscode-loi/loi-lsp-2.1.0.vsix --force
```

Then run **Developer: Reload Window**.

To rebuild it, install Node.js/npm and run from the repository root:

```sh
python editors/vscode-loi/build_vsix.py
```

The script installs the locked dependencies, runs the extension tests, bundles
`dist/extension.js` with esbuild and packages the VSIX without `node_modules`.
Press F5 in this directory to launch an Extension Development Host instead. Keep
the source modules as build-free CommonJS; `npm install` installs the runtime
and build dependencies.

## Finding the binaries

With the default setting the extension looks, in order, at:

1. `PATH`, honoring Windows `PATHEXT` and quoted entries;
2. `target/debug` and `target/release` of every workspace folder **and its
   parent directories** (so opening a subdirectory of a checkout works);
3. `$CARGO_HOME/bin` and `~/.cargo/bin`.

The same discovery applies to `loi.compiler`. `loi.lsp.command` still accepts
absolute paths, `${workspaceFolder}` and directories.

## Troubleshooting

- **No highlighting:** the extension is not installed or the window was not
  reloaded; check `code --list-extensions | grep loi`.
- **"Loi: no server":** `loi lsp --probe` failed because the compiler was not
  found or predates `loi lsp`. Set `loi.compiler` to the absolute path of
  `target/debug/loi`, or set `loi.lsp.command` to a `loi-lsp` binary.
- **Server output:** Command Palette → **Loi: Show Output**.
- **Compiler not found in fallback mode:** set `loi.compiler` to the absolute
  path of `target/debug/loi`.
