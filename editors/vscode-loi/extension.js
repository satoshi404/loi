// Language client for the Loi language server, plus the compiler tasks and the
// check-on-save fallback used when the server cannot start. Follows the Goose
// VS Code extension: the compiler itself serves `loi lsp` after a `--probe`
// check, the standalone `loi-lsp` binary stays supported through
// `loi.lsp.command`, and the compiler is the safety net.
'use strict';

const path = require('node:path');
const vscode = require('vscode');
const { settings, argumentsFor } = require('./config');
const {
  parseJsonDiagnostics,
  parseShortDiagnostics,
  failureMessage,
  runCompiler,
  CheckQueue,
} = require('./diagnostics');
const { probe, serverSetup, createClient } = require('./client');

const isLoi = (doc) => doc && doc.languageId === 'loi' && doc.uri.scheme === 'file';

// What deactivation stops: the language server of the window, if one runs.
let stopOnDeactivate = async () => {};
let statusBar;
let output;

function showReferences(uri, position, locations) {
  const at = new vscode.Position(position.line, position.character);
  const asRange = (range) =>
    new vscode.Range(
      new vscode.Position(range.start.line, range.start.character),
      new vscode.Position(range.end.line, range.end.character)
    );
  const references = locations.map(
    (location) => new vscode.Location(vscode.Uri.parse(location.uri), asRange(location.range))
  );
  return vscode.commands.executeCommand(
    'editor.action.showReferences',
    vscode.Uri.parse(uri),
    at,
    references
  );
}

function reportServerFailure(setup, error) {
  if (statusBar) statusBar.text = '$(error) Loi: no server';
  if (setup.missing) {
    const setting = setup.args.length ? 'loi.compiler' : 'loi.lsp.command';
    void vscode.window
      .showErrorMessage(
        `Loi language server not available: ${setup.command} ${setup.args.join(' ')} --probe failed. Build the compiler with \`cargo build\` and add target/debug to PATH, or set ${setting}.`,
        'Open Settings'
      )
      .then((choice) => {
        if (choice === 'Open Settings') {
          void vscode.commands.executeCommand('workbench.action.openSettings', setting);
        }
      });
    return;
  }
  // The binary exists but did not start: the launcher's own message (a failed
  // compile, a missing compiler, a protocol error) is already in the output
  // channel, so point there instead of asking for a path that is correct.
  void vscode.window
    .showWarningMessage(
      `The Loi language server did not start (${error.message}). Checking saved files with the compiler instead; see the Loi output for details.`,
      'Show Output',
      'Restart'
    )
    .then((choice) => {
      if (choice === 'Show Output') output?.show();
      if (choice === 'Restart') void vscode.commands.executeCommand('loi.restart');
    });
}

async function activate(context) {
  output = vscode.window.createOutputChannel('Loi');
  const diagnostics = vscode.languages.createDiagnosticCollection('loi');
  let disposed = false;
  let publication = 0;
  let reportedFailure = '';
  let reportedServerFailure = '';
  let server = { status: 'off' };
  let fallback;
  // What the last fallback check of each entry file found.
  let checked = new Map();

  statusBar = vscode.window.createStatusBarItem('loi.status', vscode.StatusBarAlignment.Left, 4);
  statusBar.name = 'Loi';
  statusBar.command = 'loi.showOutput';

  function loiDiagnostics() {
    const result = [];
    for (const [uri, items] of vscode.languages.getDiagnostics()) {
      if (uri.fsPath.endsWith('.loi')) result.push(...items);
    }
    return result;
  }

  // The bottom status bar: the server's errors while it runs, otherwise the
  // last compiler check, marked stale once sources change.
  function updateStatus() {
    const doc = vscode.window.activeTextEditor?.document;
    if (!vscode.workspace.isTrusted || !isLoi(doc)) {
      statusBar.hide();
      return;
    }
    statusBar.command = 'loi.showOutput';
    statusBar.backgroundColor = undefined;
    if (server.status !== 'off') {
      if (server.status === 'starting') {
        statusBar.text = '$(sync~spin) Loi: Starting';
        statusBar.tooltip = 'Starting the Loi language server.';
      } else {
        const items = loiDiagnostics();
        const errors = items.filter((item) => item.severity === vscode.DiagnosticSeverity.Error).length;
        const warnings = items.filter((item) => item.severity === vscode.DiagnosticSeverity.Warning).length;
        if (errors) {
          statusBar.text = `$(error) Loi: ${errors}`;
          statusBar.tooltip = 'The Loi language server reports errors. Click to open Problems.';
          statusBar.command = 'workbench.actions.view.problems';
        } else if (warnings) {
          statusBar.text = `$(warning) Loi: ${warnings}`;
          statusBar.tooltip = 'The Loi language server reports warnings. Click to open Problems.';
          statusBar.command = 'workbench.actions.view.problems';
        } else {
          statusBar.text = '$(check) Loi';
          statusBar.tooltip = 'The Loi language server reports no problems. Click to open the Loi output.';
        }
      }
      statusBar.show();
      return;
    }
    if (!fallback) {
      statusBar.hide();
      return;
    }
    const config = settings(vscode, doc.uri);
    const running = queue.jobs.has(config.file);
    const last = checked.get(config.file);
    if (running) {
      statusBar.text = '$(sync~spin) Loi: Checking';
      statusBar.tooltip = 'Checking the saved files.';
    } else if (!last) {
      statusBar.text = '$(circle-outline) Loi';
      statusBar.tooltip = config.checkOnSave
        ? 'Not checked yet. Save to check.'
        : 'Not checked yet. Run Loi: Check Program.';
    } else if (last.problem) {
      statusBar.text = `$(warning) Loi: ${last.problem.title}`;
      statusBar.tooltip = last.problem.message;
      statusBar.backgroundColor = new vscode.ThemeColor('statusBarItem.warningBackground');
    } else if (last.errors > 0) {
      statusBar.text = `$(error) Loi: ${last.errors} error${last.errors === 1 ? '' : 's'}`;
      statusBar.tooltip = 'The last Loi check found errors. Click to open Problems.';
      statusBar.command = 'workbench.actions.view.problems';
    } else {
      statusBar.text = '$(check) Loi';
      statusBar.tooltip = 'The last Loi check found no errors. Click to open the Loi output.';
    }
    if (last?.stale && !running) statusBar.text += ' (stale)';
    statusBar.show();
  }

  // A check result as editor diagnostics, built against the sources it
  // checked: a stale result keeps its ranges while the files are edited.
  async function build(result) {
    const { config, error, output: text, diagnostics: items } = result;
    const lines = new Map();
    async function sourceLine(file, line) {
      if (!lines.has(file)) {
        const open = vscode.workspace.textDocuments.find((doc) => doc.uri.fsPath === file);
        try {
          const source = open
            ? open.getText()
            : Buffer.from(await vscode.workspace.fs.readFile(vscode.Uri.file(file))).toString('utf8');
          lines.set(file, source.split(/\r?\n/));
        } catch {
          lines.set(file, []);
        }
      }
      return lines.get(file)[line];
    }
    const parsed = items
      ? await parseJsonDiagnostics(items, config.cwd, sourceLine)
      : parseShortDiagnostics(text, config.cwd);
    output.appendLine(
      `> ${config.compiler} ${(result.args || argumentsFor('check', config))
        .map((arg) => JSON.stringify(arg))
        .join(' ')}`
    );

    // A failure with no source location is not an error on any line: list it
    // on the checked file at an empty range, and in the status bar.
    let problem;
    if (error && !parsed.some((item) => item.severity === 'error')) {
      output.appendLine(error.message);
      const missing = error.code === 'ENOENT';
      const message = missing
        ? `Loi compiler not found: ${config.compiler}. Set loi.compiler to the executable.`
        : error.killed
          ? `Loi check exceeded ${config.timeout} ms or was terminated.`
          : failureMessage(text) || error.message;
      problem = {
        message,
        title: missing ? 'Compiler Not Found' : error.killed ? 'Check Timed Out' : 'Check Failed',
      };
      parsed.push({
        file: config.file,
        line: 0,
        column: 0,
        empty: true,
        severity: 'warning',
        message: `Loi check failed: ${message}`,
        related: [],
      });
      if (missing && reportedFailure !== message) {
        reportedFailure = message;
        void vscode.window.showWarningMessage(message);
      }
    } else if (!error) {
      reportedFailure = '';
    }

    const files = new Map();
    let errors = 0;
    for (const item of parsed) {
      const line = (await sourceLine(item.file, item.line)) ?? '';
      const start =
        item.column === undefined
          ? Math.max(0, line.search(/\S/))
          : Math.min(item.column, line.length);
      const from = new vscode.Position(item.line, start);
      let range;
      if (item.empty) {
        range = new vscode.Range(from, from);
      } else if (item.endLine !== undefined) {
        const endLine = item.endLine === item.line ? line : (await sourceLine(item.file, item.endLine)) ?? '';
        const to = new vscode.Position(item.endLine, Math.min(item.endColumn ?? 0, endLine.length));
        range = new vscode.Range(from, to.isBefore(from) ? from : to);
      } else {
        const end =
          item.column === undefined
            ? line.length
            : Math.min(
                line.length,
                start + (line.slice(start).match(/^[A-Za-z_][A-Za-z0-9_]*/)?.[0].length || 1)
              );
        range = new vscode.Range(item.line, start, item.line, Math.max(start, end));
      }
      const severity =
        item.severity === 'warning'
          ? vscode.DiagnosticSeverity.Warning
          : item.severity === 'info'
            ? vscode.DiagnosticSeverity.Information
            : vscode.DiagnosticSeverity.Error;
      const diagnostic = new vscode.Diagnostic(range, item.message, severity);
      diagnostic.source = 'Loi';
      diagnostic.relatedInformation = item.related.map(
        (frame) =>
          new vscode.DiagnosticRelatedInformation(
            new vscode.Location(
              vscode.Uri.file(frame.file),
              new vscode.Range(frame.line, frame.column ?? 0, frame.line, frame.column ?? 0)
            ),
            frame.message
          )
      );
      const entry = files.get(item.file) || [];
      if (entry.some((other) => other.message === diagnostic.message && other.range.isEqual(range))) {
        continue;
      }
      entry.push(diagnostic);
      files.set(item.file, entry);
      if (severity === vscode.DiagnosticSeverity.Error) errors++;
    }
    return { files, problem, errors };
  }

  const built = new WeakMap();
  async function publish(results) {
    if (disposed || !fallback) return;
    const generation = ++publication;
    const current = [...results.values()];
    for (const result of current) {
      if (!built.has(result)) built.set(result, build(result));
    }
    const found = await Promise.all(current.map((result) => built.get(result)));
    if (disposed || generation !== publication) return;
    const grouped = new Map();
    checked = new Map();
    current.forEach((result, i) => {
      const { files, problem, errors } = found[i];
      checked.set(result.config.file, { problem, errors, stale: !!result.stale });
      for (const [file, items] of files) {
        const entry = grouped.get(file) || [];
        for (const diagnostic of items) {
          if (!entry.some((other) => other.message === diagnostic.message && other.range.isEqual(diagnostic.range))) {
            entry.push(diagnostic);
          }
        }
        grouped.set(file, entry);
      }
    });
    diagnostics.clear();
    diagnostics.set([...grouped].map(([file, items]) => [vscode.Uri.file(file), items]));
    updateStatus();
  }

  const queue = new CheckQueue(runCompiler, (results) => {
    void publish(results).catch((error) => output.appendLine(`Diagnostics: ${error.message}`));
  });
  const cwdOf = (doc) => settings(vscode, doc.uri).cwd;
  const dirtyIn = (cwd) =>
    vscode.workspace.textDocuments.some((doc) => isLoi(doc) && doc.isDirty && cwdOf(doc) === cwd);

  function check(doc) {
    if (disposed || !fallback || !vscode.workspace.isTrusted || !isLoi(doc) || doc.isDirty) return;
    const config = settings(vscode, doc.uri);
    if (config.checkOnSave && !dirtyIn(config.cwd)) void queue.schedule(config);
  }

  function recheck(cwd) {
    if (!fallback) return;
    const entries = new Map();
    for (const doc of vscode.workspace.textDocuments) {
      if (!isLoi(doc)) continue;
      const config = settings(vscode, doc.uri);
      if (config.checkOnSave && !entries.has(config.file)) entries.set(config.file, { doc, cwd: config.cwd });
    }
    queue.retain((file) => entries.has(file));
    for (const entry of entries.values()) {
      if (!cwd || entry.cwd === cwd) check(entry.doc);
    }
  }

  function refresh(cwd) {
    queue.stale(cwd);
    recheck(cwd);
  }

  // The safety net: compiler checks of saved files, with the same status bar,
  // output channel and file watcher the server path uses.
  function startFallback() {
    if (fallback || disposed) return;
    const watcher = vscode.workspace.createFileSystemWatcher('**/*.loi');
    const changedOnDisk = async (uri) => {
      const cwd = settings(vscode, uri).cwd;
      let modified = Infinity;
      try {
        modified = (await vscode.workspace.fs.stat(uri)).mtime;
      } catch {
        /* Deleted file. */
      }
      if (disposed || !fallback) return;
      const existing = [...queue.results.values(), ...queue.jobs.values()].filter(
        (item) => item.config.cwd === cwd && !item.stale
      );
      if (existing.length && existing.every((item) => item.startedAt === undefined || item.startedAt > modified)) {
        return;
      }
      refresh(cwd);
    };
    fallback = vscode.Disposable.from(
      vscode.workspace.onDidOpenTextDocument(check),
      vscode.workspace.onDidSaveTextDocument((doc) => {
        if (isLoi(doc)) refresh(cwdOf(doc));
      }),
      vscode.workspace.onDidChangeTextDocument((event) => {
        if (isLoi(event.document) && event.contentChanges.length) queue.stale(cwdOf(event.document));
      }),
      vscode.workspace.onDidCloseTextDocument((doc) => {
        if (isLoi(doc)) refresh(cwdOf(doc));
      }),
      watcher,
      watcher.onDidCreate(changedOnDisk),
      watcher.onDidChange(changedOnDisk),
      watcher.onDidDelete(changedOnDisk)
    );
    recheck();
    updateStatus();
  }

  function stopFallback() {
    if (!fallback) return;
    fallback.dispose();
    fallback = undefined;
    queue.invalidate();
    checked = new Map();
    diagnostics.clear();
  }

  // --- the language server -------------------------------------------------

  async function stopServer() {
    const client = server.client;
    server = { status: 'off' };
    if (client) {
      try {
        await client.stop();
      } catch {
        /* It may be gone already. */
      }
    }
    updateStatus();
  }

  // The server process ending on its own: stop the client (so languageclient
  // does not keep restarting and spamming the output) and keep diagnostics
  // available with compiler checks.
  function serverStopped(client) {
    if (disposed || server.client !== client || server.status !== 'running') return;
    server = { status: 'off' };
    output.appendLine('The Loi language server stopped.');
    void client.stop().catch(() => {});
    if (!fallback) startFallback();
    void vscode.window
      .showWarningMessage(
        'The Loi language server stopped. Checking saved files with the compiler instead.',
        'Show Output'
      )
      .then((choice) => {
        if (choice === 'Show Output') output.show();
      });
    updateStatus();
  }
  stopOnDeactivate = stopServer;

  async function startServer(setup, version) {
    await stopServer();
    if (disposed) return;
    const languageclient = require('vscode-languageclient/node');
    const client = createClient(
      languageclient,
      setup,
      output,
      vscode.workspace.createFileSystemWatcher('**/*.loi')
    );
    server = { status: 'starting', client, setup, version };
    updateStatus();
    const command = [setup.command, ...setup.args.map((arg) => JSON.stringify(arg))].join(' ');
    output.appendLine(`> ${command} (language server, protocol ${version})`);
    // A server that exits after start() resolved (crash, killed, launcher
    // error) would otherwise leave the status bar at "running" and no
    // diagnostics behind.
    client.onDidChangeState?.((event) => {
      if (event.newState === languageclient.State?.Stopped) serverStopped(client);
    });
    try {
      await client.start();
      if (server.client !== client) return;
      server.status = 'running';
      reportedServerFailure = '';
      output.appendLine('The Loi language server is ready.');
    } catch (error) {
      if (server.client !== client) return;
      output.appendLine(`The Loi language server did not start: ${error.message}`);
      server = { status: 'off' };
      // Stop the client's own restart loop: the fallback checks below take
      // over, and repeated launcher messages would only flood the output.
      try {
        await client.stop();
      } catch {
        /* It may be gone already. */
      }
      if (disposed) return;
      if (reportedServerFailure !== error.message) {
        reportedServerFailure = error.message;
        reportServerFailure(setup, error);
      }
      startFallback();
    }
    updateStatus();
  }

  // Which mode runs: the server where the setting asks for one, the workspace
  // is trusted and `<command> <args> --probe` answers, else compiler checks of
  // saved files. Decided again on a settings change, a new folder, trust, or a
  // restart; a running server for the same setup stays.
  let deciding = Promise.resolve();
  function decide(restart = false) {
    deciding = deciding
      .then(async () => {
        if (disposed) return;
        const setup = serverSetup(vscode);
        if (!vscode.workspace.isTrusted || !setup.enabled) {
          stopFallback();
          await stopServer();
          return;
        }
        const version = await probe(setup.command, setup.args, setup.cwd);
        if (disposed) return;
        if (!version) {
          stopFallback();
          await stopServer();
          if (disposed) return;
          const key = `${setup.command} ${setup.args.join(' ')}`;
          if (reportedServerFailure !== key) {
            reportedServerFailure = key;
            reportServerFailure(setup, new Error(`probe failed for ${key}`));
          }
          startFallback();
          return;
        }
        if (!restart && server.client && JSON.stringify(server.setup) === JSON.stringify(setup)) return;
        stopFallback();
        await startServer(setup, version);
      })
      .catch((error) => output.appendLine(`Language server: ${error.message}`));
    return deciding;
  }

  // The document a command acts on, the active editor's or the one at `uri`,
  // with the open Loi files of its folder saved first.
  async function savedDocument(uri) {
    const pick = async () =>
      uri
        ? vscode.workspace.openTextDocument(uri).then((doc) => doc, () => undefined)
        : vscode.window.activeTextEditor?.document;
    const doc = await pick();
    if (!doc || doc.languageId !== 'loi') return undefined;
    if (!vscode.workspace.isTrusted) {
      void vscode.window.showWarningMessage('Trust this workspace to run the Loi compiler.');
      return undefined;
    }
    if (doc.isUntitled && !(await doc.save())) return undefined;
    const active = await pick();
    if (!active || !isLoi(active)) return undefined;
    const cwd = cwdOf(active);
    for (const open of vscode.workspace.textDocuments) {
      if (isLoi(open) && open.isDirty && cwdOf(open) === cwd && !(await open.save())) return undefined;
    }
    return active;
  }

  function makeTask(definition, uri, scope, name) {
    if (!vscode.workspace.isTrusted || uri.scheme !== 'file') return undefined;
    const config = settings(vscode, uri, definition, typeof scope === 'object' ? scope : undefined);
    const titles = { check: 'Check Program', build: 'Build Executable', gen: 'Generate C' };
    if (!titles[definition.action]) return undefined;
    const task = new vscode.Task(
      { ...definition, type: 'loi', file: config.file },
      scope || config.folder || vscode.TaskScope.Workspace,
      name || titles[definition.action],
      'Loi',
      new vscode.ProcessExecution(config.compiler, argumentsFor(definition.action, config), {
        cwd: config.cwd,
      }),
      '$loi'
    );
    task.presentationOptions = {
      reveal: vscode.TaskRevealKind.Always,
      panel: vscode.TaskPanelKind.Dedicated,
      clear: true,
    };
    return task;
  }

  context.subscriptions.push(
    diagnostics,
    output,
    statusBar,
    {
      dispose() {
        disposed = true;
        stopFallback();
        queue.invalidate();
        void stopServer();
      },
    },
    vscode.window.onDidChangeActiveTextEditor(() => updateStatus()),
    vscode.languages.onDidChangeDiagnostics(() => {
      if (server.status !== 'off') updateStatus();
    }),
    vscode.workspace.onDidGrantWorkspaceTrust(() => {
      updateStatus();
      void decide();
    }),
    vscode.commands.registerCommand('loi.showReferences', showReferences),
    vscode.commands.registerCommand('loi.showOutput', () => output.show()),
    vscode.commands.registerCommand('loi.restart', () => decide(true)),
    vscode.commands.registerCommand('loi.check', async () => {
      const doc = await savedDocument();
      if (!doc) return;
      // With the server checking as the program is edited, an explicit check
      // shows the compiler's whole output in a terminal.
      if (server.status !== 'off') {
        await vscode.tasks.executeTask(makeTask({ type: 'loi', action: 'check' }, doc.uri));
        return;
      }
      const completed = await queue.schedule(settings(vscode, doc.uri), 0);
      if (completed) output.show(true);
    }),
    ...['build', 'gen'].map((action) =>
      vscode.commands.registerCommand(`loi.${action}`, async () => {
        const doc = await savedDocument();
        if (doc) await vscode.tasks.executeTask(makeTask({ type: 'loi', action }, doc.uri));
      })
    ),
    vscode.tasks.registerTaskProvider('loi', {
      provideTasks() {
        if (!vscode.workspace.isTrusted) return [];
        const doc = vscode.window.activeTextEditor?.document;
        if (doc && isLoi(doc)) {
          return ['check', 'build', 'gen'].map((action) => makeTask({ type: 'loi', action }, doc.uri));
        }
        // A configured entry file is buildable even when another editor (or
        // just the Run view) has focus.
        return (vscode.workspace.workspaceFolders || []).flatMap((folder) => {
          const entry = vscode.workspace.getConfiguration('loi', folder.uri).get('entryFile', '');
          if (!entry) return [];
          const uri = vscode.Uri.file(path.resolve(folder.uri.fsPath, entry));
          return ['check', 'build', 'gen'].map((action) => makeTask({ type: 'loi', action }, uri, folder));
        });
      },
      resolveTask(task) {
        if (!vscode.workspace.isTrusted) return undefined;
        const folder = typeof task.scope === 'object' ? task.scope : undefined;
        const active = vscode.window.activeTextEditor?.document;
        const base = folder?.uri.fsPath;
        const file = task.definition.file;
        const configuredEntry = folder && vscode.workspace.getConfiguration('loi', folder.uri).get('entryFile', '');
        const uri =
          file && base && !file.includes('${file}')
            ? vscode.Uri.file(path.resolve(base, file))
            : active && isLoi(active) && (!base || cwdOf(active) === base)
              ? active.uri
              : configuredEntry
                ? vscode.Uri.file(path.resolve(base, configuredEntry))
                : undefined;
        if (!uri) return undefined;
        const resolved = makeTask(task.definition, uri, task.scope, task.name);
        if (resolved) {
          resolved.definition = task.definition;
          resolved.presentationOptions = task.presentationOptions;
          if (task.group) resolved.group = task.group;
          resolved.problemMatchers = task.problemMatchers.length ? task.problemMatchers : ['$loi'];
          resolved.runOptions = task.runOptions;
        }
        return resolved;
      },
    }),
    vscode.workspace.onDidChangeConfiguration((event) => {
      if (!event.affectsConfiguration('loi')) return;
      if (fallback) {
        queue.invalidate();
        recheck();
      }
      void decide();
    }),
    vscode.workspace.onDidChangeWorkspaceFolders(() => {
      if (fallback) {
        queue.invalidate();
        recheck();
      }
      void decide();
    }),
    // A Loi file opened without a folder decides the server's working
    // directory: the first one starts the server.
    vscode.workspace.onDidOpenTextDocument((doc) => {
      if (isLoi(doc) && !vscode.workspace.workspaceFolders?.length && server.status === 'off') {
        void decide();
      }
    })
  );

  updateStatus();
  await decide();
  return { server: () => server };
}

function deactivate() {
  return stopOnDeactivate();
}

module.exports = { activate, deactivate };
