// Starting the language server, and where its generated cache lives.
// The default server is `loi lsp` from the compiler itself, as Goose uses
// `goose lsp`; `loi.lsp.command` keeps the standalone `loi-lsp` binary usable.
// The launcher compiles the server on first use, so the cache directory must
// exist and be writable before the first `initialize` arrives.
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFile } = require('node:child_process');
const { expandVariables, fileCandidates, firstExisting, isDirectory, isFile, resolveCommand, resolveCompiler, workspaceDirectories } = require('./path-resolution');

const isLoi = (doc) => doc && doc.languageId === 'loi' && doc.uri.scheme === 'file';

function cacheDirectory(config, workspace) {
  const configured = expandVariables(config.get('lsp.cacheDir', ''), workspace);
  const directory = configured || path.join(os.tmpdir(), 'loi-lsp-vscode');
  fs.mkdirSync(directory, { recursive: true });
  return directory;
}

/// Whether the executable serves the LSP protocol: `<command> <args> --probe`
/// prints `loi lsp <version>` and exits 0. Resolves to the version, or
/// undefined when the executable is missing or has no server.
function probe(command, args = [], cwd = process.cwd(), spawn = execFile) {
  return new Promise((resolve) => {
    spawn(
      command,
      [...args, '--probe'],
      { cwd, timeout: 10000, windowsHide: true, encoding: 'utf8', shell: false },
      (error, stdout) => {
        const match = !error && /^loi lsp (\S+)/.exec(String(stdout || ''));
        resolve(match ? match[1] : undefined);
      }
    );
  });
}

/// What the server is started with: the first workspace folder (or the folder
/// of the open Loi file when there is none), its compiler, and the cache the
/// launcher compiles into. With `loi.lsp.command` empty, the compiler itself
/// serves `loi lsp`; an explicit setting starts that executable with no extra
/// arguments (for example the standalone `loi-lsp` launcher). One server serves
/// the window, as with other language clients.
function serverSetup(vscode) {
  const folders = vscode.workspace.workspaceFolders || [];
  const active = vscode.window.activeTextEditor?.document;
  const doc = isLoi(active) ? active : vscode.workspace.textDocuments.find(isLoi);
  const workspace = folders[0]?.uri.fsPath || (doc ? path.dirname(doc.uri.fsPath) : process.cwd());
  const workspaces = folders.length > 0 ? folders.map((folder) => folder.uri.fsPath) : [workspace];
  const config = vscode.workspace.getConfiguration('loi', folders[0]?.uri || doc?.uri);
  const directories = workspaceDirectories(workspaces);

  const configuredServer = String(config.get('lsp.command', '') || '').trim();
  let command;
  let args;
  if (configuredServer) {
    command = resolveCommand(configuredServer, workspaces, directories);
    // An explicit directory setting points at the folder that holds the server.
    if (!isFile(command) && isDirectory(command)) {
      command = firstExisting(fileCandidates(path.join(command, 'loi-lsp'))) || command;
    }
    args = [];
  } else {
    command = resolveCommand(config.get('compiler', 'loi'), workspaces, directories);
    args = ['lsp'];
  }

  const compilerSetting = config.get('compiler', 'loi');
  const compiler = resolveCompiler(compilerSetting, workspaces, command);
  const env = {
    ...process.env,
    LOI_LSP_CACHE_DIR: cacheDirectory(config, workspace),
  };
  if (compilerSetting !== 'loi' || path.isAbsolute(compiler)) {
    env.LOI_COMPILER = compiler;
  } else {
    // Let the launcher pick the compiler next to the server, or the one in
    // LOI_COMPILER, instead of forcing this window's PATH order on it.
    delete env.LOI_COMPILER;
  }
  const stdlibSetting = config.get('stdlibPath', '');
  const stdlib = stdlibSetting ? path.resolve(workspace, expandVariables(stdlibSetting, workspace)) : '';
  if (stdlib) {
    env.LOI_STDLIB_DIR = stdlib;
  }

  return {
    enabled: config.get('useLanguageServer', true),
    command,
    args,
    compiler,
    stdlib,
    cwd: workspace,
    env,
    missing: !isFile(command),
  };
}

function createClient(languageclient, setup, output, watcher) {
  const { LanguageClient, TransportKind } = languageclient;
  return new LanguageClient('loi', 'Loi Language Server', {
    command: setup.command,
    args: setup.args,
    options: { cwd: setup.cwd, env: setup.env },
    transport: TransportKind.stdio,
  }, {
    documentSelector: [{ scheme: 'file', language: 'loi' }],
    initializationOptions: { stdlib: setup.stdlib || '' },
    outputChannel: output,
    synchronize: {
      configurationSection: 'loi',
      fileEvents: watcher,
    },
  });
}

module.exports = { cacheDirectory, probe, serverSetup, createClient };
