// Language client for the Loi language server.
// `loi-lsp` is a separate stdio executable, like clangd. Install dependencies
// with `npm install`, then press F5 in VS Code to run an Extension Development
// Host. Plain CommonJS keeps the extension build-free.
const os = require("os");
const path = require("path");
const vscode = require("vscode");
const { LanguageClient, TransportKind } = require("vscode-languageclient/node");
const {
  expandVariables,
  fileCandidates,
  firstExisting,
  isDirectory,
  isFile,
  resolveCommand,
  resolveCompiler,
  workspaceDirectories,
} = require("./path-resolution");

let client;
let statusBar;

function cacheDirectory(config, workspace) {
  const configured = expandVariables(config.get("lsp.cacheDir", ""), workspace);
  const directory = configured || path.join(os.tmpdir(), "loi-lsp-vscode");
  fs.mkdirSync(directory, { recursive: true });
  return directory;
}

function reportMissingServer(command) {
  if (statusBar) {
    statusBar.text = "$(error) Loi: no server";
  }
  const message =
    `Loi language server not found: ${command}. ` +
    "Build it with `cargo build` and add `target/debug` to PATH, " +
    "or set loi.lsp.command to the absolute path of loi-lsp.";
  vscode.window
    .showErrorMessage(message, "Open Settings")
    .then((choice) => {
      if (choice === "Open Settings") {
        vscode.commands.executeCommand("workbench.action.openSettings", "loi.lsp.command");
      }
    });
}

/// Reflect the compiler diagnostics published by the server in the status
/// bar, like Goose's VS Code extension does. Only `.loi` documents count.
function refreshStatus(diagnosticsChanged) {
  if (!statusBar) {
    return;
  }
  let errors = 0;
  let warnings = 0;
  const uris = diagnosticsChanged
    ? diagnosticsChanged.uris
    : vscode.languages.getDiagnostics().map(([uri]) => uri);
  for (const uri of uris) {
    if (!uri.fsPath.endsWith(".loi")) {
      continue;
    }
    for (const diagnostic of vscode.languages.getDiagnostics(uri)) {
      if (diagnostic.severity === vscode.DiagnosticSeverity.Error) {
        errors += 1;
      } else if (diagnostic.severity === vscode.DiagnosticSeverity.Warning) {
        warnings += 1;
      }
    }
  }
  if (errors > 0) {
    statusBar.text = `$(error) Loi: ${errors}`;
  } else if (warnings > 0) {
    statusBar.text = `$(warning) Loi: ${warnings}`;
  } else {
    statusBar.text = "$(check) Loi";
  }
}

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
    "editor.action.showReferences",
    vscode.Uri.parse(uri),
    at,
    references
  );
}

function activate(context) {
  statusBar = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
  statusBar.name = "Loi";
  statusBar.tooltip = "Loi diagnostics (opens Problems)";
  statusBar.command = "workbench.action.problems.focus";
  statusBar.text = "$(sync~spin) Loi";
  statusBar.show();
  context.subscriptions.push(statusBar);
  context.subscriptions.push(vscode.languages.onDidChangeDiagnostics(refreshStatus));
  context.subscriptions.push(
    vscode.commands.registerCommand("loi.showReferences", showReferences)
  );
  context.subscriptions.push(
    vscode.commands.registerCommand("loi.restart", () =>
      client ? client.restart() : vscode.window.showErrorMessage("Loi language server is not running")
    )
  );
  context.subscriptions.push(
    vscode.commands.registerCommand("loi.showOutput", () => {
      if (client) {
        client.outputChannel.show();
      }
    })
  );

  const config = vscode.workspace.getConfiguration("loi");
  const workspaces = (vscode.workspace.workspaceFolders || []).map(
    (folder) => folder.uri.fsPath
  );
  const workspace = workspaces[0] || process.cwd();
  const directories = workspaceDirectories(workspaces.length > 0 ? workspaces : [workspace]);
  let command = resolveCommand(
    config.get("lsp.command", "loi-lsp"),
    workspaces.length > 0 ? workspaces : [workspace],
    directories
  );

  // `loi.lsp.command` may point at a directory; let the launcher live there.
  if (!isFile(command) && isDirectory(command)) {
    command = firstExisting(fileCandidates(path.join(command, "loi-lsp"))) || command;
  }

  if (!isFile(command)) {
    reportMissingServer(command);
    return;
  }

  const compilerSetting = config.get("compiler", "loi");
  const compiler = resolveCompiler(
    compilerSetting,
    workspaces.length > 0 ? workspaces : [workspace],
    command
  );
  const env = {
    ...process.env,
    LOI_LSP_CACHE_DIR: cacheDirectory(config, workspace),
  };
  if (compilerSetting !== "loi" || path.isAbsolute(compiler)) {
    env.LOI_COMPILER = compiler;
  } else {
    // Let the launcher pick the compiler next to the server, or the one
    // already present in LOI_COMPILER, instead of forcing a bare `loi`.
    delete env.LOI_COMPILER;
  }

  const serverOptions = {
    command,
    args: [],
    options: {
      cwd: workspace,
      env,
    },
    transport: TransportKind.stdio,
  };
  const clientOptions = {
    documentSelector: [{ scheme: "file", language: "loi" }],
    outputChannelName: "Loi Language Server",
    synchronize: {
      configurationSection: "loi",
      fileEvents: vscode.workspace.createFileSystemWatcher("**/*.loi"),
    },
  };

  client = new LanguageClient("loi", "Loi Language Server", serverOptions, clientOptions);
  context.subscriptions.push(client.start());
  refreshStatus();
}

function deactivate() {
  return client ? client.stop() : undefined;
}

module.exports = { activate, deactivate };
