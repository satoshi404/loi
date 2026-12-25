'use strict';

// Activating the extension needs the editor API. A small stub covers what
// activate() touches, so a missing require or a bad command registration fails
// here instead of only inside VS Code.
const Module = require('node:module');
const test = require('node:test');
const assert = require('node:assert');

function disposable() {
  return { dispose() {} };
}

const registered = [];
const commands = new Map();
let taskProvider;
const fakeVscode = {
  StatusBarAlignment: { Left: 1, Right: 2 },
  TaskScope: { Workspace: 1 },
  TaskRevealKind: { Always: 1 },
  TaskPanelKind: { Dedicated: 2 },
  DiagnosticSeverity: { Error: 0, Warning: 1, Information: 2 },
  ThemeColor: class {},
  Position: class {},
  Range: class {},
  Uri: { file: (file) => ({ fsPath: file, scheme: 'file', toString: () => `file://${file}` }), parse: (value) => ({ value }) },
  Location: class {},
  Diagnostic: class {},
  DiagnosticRelatedInformation: class {},
  Disposable: { from: (...items) => ({ dispose: () => items.forEach((item) => item.dispose?.()) }) },
  commands: {
    registerCommand(id, handler) {
      commands.set(id, handler);
      registered.push(id);
      return disposable();
    },
    executeCommand: async () => undefined,
  },
  window: {
    activeTextEditor: undefined,
    createOutputChannel: () => ({ appendLine() {}, show() {}, dispose() {} }),
    createStatusBarItem: () => ({ show() {}, hide() {}, dispose() {} }),
    showErrorMessage: async () => undefined,
    showWarningMessage: async () => undefined,
    onDidChangeActiveTextEditor: () => disposable(),
  },
  languages: {
    createDiagnosticCollection: () => ({ clear() {}, set() {}, dispose() {} }),
    getDiagnostics: () => [],
    onDidChangeDiagnostics: () => disposable(),
  },
  workspace: {
    workspaceFolders: [],
    textDocuments: [],
    isTrusted: true,
    getConfiguration: () => ({ get: (_key, fallback) => fallback }),
    getWorkspaceFolder: () => undefined,
    createFileSystemWatcher: () => ({
      onDidCreate: () => disposable(),
      onDidChange: () => disposable(),
      onDidDelete: () => disposable(),
      dispose() {},
    }),
    onDidOpenTextDocument: () => disposable(),
    onDidSaveTextDocument: () => disposable(),
    onDidChangeTextDocument: () => disposable(),
    onDidCloseTextDocument: () => disposable(),
    onDidChangeConfiguration: () => disposable(),
    onDidChangeWorkspaceFolders: () => disposable(),
    onDidGrantWorkspaceTrust: () => disposable(),
    fs: { readFile: async () => new Uint8Array(), stat: async () => ({ mtime: 0 }) },
  },
  tasks: {
    registerTaskProvider: (_type, provider) => {
      taskProvider = provider;
      return disposable();
    },
    executeTask: async () => undefined,
  },
  Task: class {},
  ProcessExecution: class {},
};

class FakeClient {
  constructor() {
    this.started = false;
  }
  async start() {
    this.started = true;
  }
  async stop() {
    this.started = false;
  }
}

const originalLoad = Module._load;
Module._load = function load(request, parent, isMain) {
  if (request === 'vscode') return fakeVscode;
  if (request === 'vscode-languageclient/node') {
    return { LanguageClient: FakeClient, TransportKind: { stdio: 1 } };
  }
  return originalLoad.call(this, request, parent, isMain);
};

test('activate starts the client and registers commands and tasks', async () => {
  // The activation probe is tested through the real `loi lsp --probe` in the
  // compiler tests; here it only needs to report a protocol version.
  const client = require('../client');
  client.probe = async () => '3.17';
  const extension = require('../extension');
  const context = { subscriptions: [] };
  const result = await extension.activate(context);
  assert.ok(result && typeof result.server === 'function');
  for (const id of ['loi.check', 'loi.build', 'loi.gen', 'loi.showOutput', 'loi.restart', 'loi.showReferences']) {
    assert.ok(commands.has(id), `missing command ${id}`);
  }
  assert.ok(taskProvider);
  assert.equal(result.server().status, 'running');
  await extension.deactivate();
  for (const item of context.subscriptions) item.dispose?.();
});
