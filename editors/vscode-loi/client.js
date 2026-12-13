// Starting the `loi-lsp` server, and where its generated cache lives.
// The launcher compiles the server on first use, so the cache directory must
// exist and be writable before the first `initialize` arrives.
'use strict';

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { expandVariables, fileCandidates, firstExisting, isDirectory, isFile, resolveCommand, resolveCompiler, workspaceDirectories } = require('./path-resolution');

const isLoi = (doc) => doc && doc.languageId === 'loi' && doc.uri.scheme === 'file';

function cacheDirectory(config, workspace) {
  const configured = expandVariables(config.get('lsp.cacheDir', ''), workspace);
  const directory = configured || path.join(os.tmpdir(), 'loi-lsp-vscode');
  fs.mkdirSync(directory, { recursive: true });
  return directory;
}

/// What the server is started with: the first workspace folder (or the folder
/// of the open Loi file when there is none), its configured `loi-lsp` and
/// compiler, and the cache the launcher compiles into. One server serves the
/// window, as with other language clients.
function serverSetup(vscode) {
  const folders = vscode.workspace.workspaceFolders || [];
  const active = vscode.window.activeTextEditor?.document;
  const doc = isLoi(active) ? active : vscode.workspace.textDocuments.find(isLoi);
  const workspace = folders[0]?.uri.fsPath || (doc ? path.dirname(doc.uri.fsPath) : process.cwd());
  const workspaces = folders.length > 0 ? folders.map((folder) => folder.uri.fsPath) : [workspace];
  const config = vscode.workspace.getConfiguration('loi', folders[0]?.uri || doc?.uri);
  const directories = workspaceDirectories(workspaces);

  let command = resolveCommand(config.get('lsp.command', 'loi-lsp'), workspaces, directories);
  // `loi.lsp.command` may point at a directory; let the launcher live there.
  if (!isFile(command) && isDirectory(command)) {
    command = firstExisting(fileCandidates(path.join(command, 'loi-lsp'))) || command;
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

  return {
    enabled: config.get('useLanguageServer', true),
    command,
    compiler,
    cwd: workspace,
    env,
    args: [],
    missing: !isFile(command) && command !== 'loi-lsp' && command !== 'loi',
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
    outputChannel: output,
    synchronize: {
      configurationSection: 'loi',
      fileEvents: watcher,
    },
  });
}

module.exports = { cacheDirectory, serverSetup, createClient };
