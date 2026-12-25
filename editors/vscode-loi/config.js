// Settings shared by the language client and the compiler tasks.
// Kept free of the `vscode` module so plain Node can test it: the caller
// passes the editor's API in.
'use strict';

const path = require('node:path');
const { expandVariables, resolveCompiler } = require('./path-resolution');

function expand(value, folder, file = '') {
  return expandVariables(value, folder).replaceAll('${file}', file);
}

/// Resolve a configured path against the workspace folder. Relative paths are
/// what the settings call relative; absolute ones and `${workspaceFolder}`
/// pass through.
function absolute(value, folder, file = '') {
  return path.resolve(folder, expand(value, folder, file));
}

/// What a compiler action needs: the entry file, where it runs from, the
/// compiler, the import roots and the timeout the editor allows a check.
function settings(vscode, uri, definition = {}, taskFolder) {
  const folder = taskFolder || vscode.workspace.getWorkspaceFolder(uri);
  const cwd = folder ? folder.uri.fsPath : path.dirname(uri.fsPath);
  const config = vscode.workspace.getConfiguration('loi', taskFolder?.uri || uri);
  const entry = definition.file || config.get('entryFile', '') || uri.fsPath;
  const file = absolute(entry, cwd, uri.fsPath);
  return {
    folder,
    cwd,
    file,
    compiler: resolveCompiler(config.get('compiler', 'loi'), [cwd]),
    stdlib: config.get('stdlibPath', '')
      ? absolute(config.get('stdlibPath', ''), cwd, uri.fsPath)
      : '',
    timeout: Math.min(300000, Math.max(1000, config.get('checkTimeout', 15000))),
    checkOnSave: config.get('checkOnSave', true),
    output: definition.output
      ? absolute(definition.output, cwd, file)
      : file.replace(/\.loi$/, '') + '.c',
  };
}

/// The command line of a compiler action. `diagnostics: 'json'` asks for
/// errors and warnings as JSON on stderr, which `loi check` supports.
function argumentsFor(action, config, options = {}) {
  if (action !== 'check' && action !== 'build' && action !== 'gen') {
    throw new Error(`Unknown Loi task action: ${action}`);
  }
  const args = [action];
  if (action === 'check' && options.diagnostics) {
    args.push('--error-format', options.diagnostics);
  }
  if (config.stdlib) {
    args.push('--stdlib-dir', config.stdlib);
  }
  if (action === 'gen') {
    args.push('-o', config.output);
  }
  args.push(config.file);
  return args;
}

module.exports = { absolute, expand, settings, argumentsFor };
