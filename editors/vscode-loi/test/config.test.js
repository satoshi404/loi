'use strict';

const test = require('node:test');
const assert = require('node:assert');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { absolute, expand, settings, argumentsFor } = require('../config');

const folder = path.join(os.tmpdir(), 'loi-config-test');

test('${workspaceFolder} and ${file} expand in settings paths', () => {
  assert.equal(path.normalize(expand('${workspaceFolder}/src', folder)), path.join(folder, 'src'));
  assert.equal(expand('${file}.c', folder, 'main.loi'), 'main.loi.c');
  assert.equal(absolute('build/out', folder), path.resolve(folder, 'build/out'));
});

test('check asks for JSON diagnostics, gen writes a .c next to the source', () => {
  const config = {
    file: path.join(folder, 'main.loi'),
    stdlib: '',
    output: path.join(folder, 'main.c'),
  };
  assert.deepEqual(argumentsFor('check', config, { diagnostics: 'json' }), [
    'check',
    '--error-format',
    'json',
    config.file,
  ]);
  assert.deepEqual(argumentsFor('build', config), ['build', config.file]);
  assert.deepEqual(argumentsFor('gen', config), ['gen', '-o', config.output, config.file]);
  assert.throws(() => argumentsFor('run', config));
});

test('settings resolves entry file, stdlib and compiler for a task', () => {
  const compiler = path.join(folder, 'loi');
  const values = {
    compiler,
    entryFile: 'src/main.loi',
    stdlibPath: 'stdlib',
    checkTimeout: 5000,
    checkOnSave: false,
  };
  const vscode = {
    workspace: {
      getWorkspaceFolder: () => ({ uri: { fsPath: folder } }),
      getConfiguration: () => ({ get: (key, fallback) => (key in values ? values[key] : fallback) }),
    },
  };
  try {
    fs.mkdirSync(path.join(folder, 'src'), { recursive: true });
    fs.writeFileSync(compiler, '');
  } catch {
    /* The directory is temporary; the settings do not need the files. */
  }
  const config = settings(vscode, { fsPath: path.join(folder, 'other.loi') });
  assert.equal(config.cwd, folder);
  assert.equal(config.file, path.join(folder, 'src', 'main.loi'));
  assert.equal(config.stdlib, path.join(folder, 'stdlib'));
  assert.equal(config.compiler, compiler);
  assert.equal(config.timeout, 5000);
  assert.equal(config.checkOnSave, false);
  assert.equal(config.output, path.join(folder, 'src', 'main.c'));
  fs.rmSync(folder, { recursive: true, force: true });
});
