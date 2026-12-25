'use strict';

const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { probe, serverSetup, createClient } = require('../client');

test('probe accepts loi lsp and loi-lsp protocol versions', async () => {
  const spawn = (command, args, options, callback) => {
    if (command === 'loi') {
      assert.deepEqual(args, ['lsp', '--probe']);
      assert.equal(options.cwd, 'work');
      callback(null, 'loi lsp 3.17\n', '');
    } else if (command === 'legacy') {
      assert.deepEqual(args, ['--probe']);
      callback(null, 'loi lsp 3.17\n', '');
    } else {
      const error = Object.assign(new Error('missing'), { code: 'ENOENT' });
      callback(error, '', '');
    }
  };
  assert.equal(await probe('loi', ['lsp'], 'work', spawn), '3.17');
  assert.equal(await probe('legacy', [], 'work', spawn), '3.17');
  assert.equal(await probe('none', ['lsp'], 'work', spawn), undefined);
});

function fakeVscode({ folders, documents = [], active, values = new Map(), cacheDir }) {
  return {
    workspace: {
      workspaceFolders: folders,
      textDocuments: documents,
      getConfiguration(_section, uri) {
        const own = values.get(uri) || {};
        return {
          get(key, fallback) {
            if (key === 'lsp.cacheDir' && cacheDir) return cacheDir;
            return key in own ? own[key] : fallback;
          },
        };
      },
    },
    window: { activeTextEditor: active ? { document: active } : undefined },
  };
}

test('serverSetup defaults to loi lsp from the compiler with cache and stdlib env', () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'loi-client-'));
  const cache = path.join(folder, 'cache');
  const root = { uri: { fsPath: folder } };
  const values = new Map([[root.uri, { stdlibPath: 'lib' }]]);
  const setup = serverSetup(
    fakeVscode({ folders: [root], documents: [], values, cacheDir: cache })
  );
  assert.equal(setup.enabled, true);
  assert.deepEqual(setup.args, ['lsp']);
  assert.equal(setup.stdlib, path.join(folder, 'lib'));
  assert.equal(setup.env.LOI_STDLIB_DIR, path.join(folder, 'lib'));
  assert.equal(setup.env.LOI_LSP_CACHE_DIR, cache);
  fs.rmSync(folder, { recursive: true, force: true });
});

test('serverSetup uses an explicit loi.lsp.command without adding lsp', () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'loi-client-'));
  const cache = path.join(folder, 'cache');
  const server = path.join(folder, 'loi-lsp');
  fs.writeFileSync(server, '');
  const root = { uri: { fsPath: folder } };
  const values = new Map([[root.uri, { 'lsp.command': server }]]);
  const setup = serverSetup(
    fakeVscode({ folders: [root], documents: [], values, cacheDir: cache })
  );
  assert.equal(setup.command, server);
  assert.deepEqual(setup.args, []);
  assert.equal(setup.missing, false);
  fs.rmSync(folder, { recursive: true, force: true });
});

test('createClient starts the server on stdio with initialization options', () => {
  let seen;
  class LanguageClient {
    constructor(id, name, server, client) {
      seen = { id, name, server, client };
    }
  }
  const output = { name: 'Loi' };
  const watcher = { kind: 'watcher' };
  const setup = {
    command: 'C:/loi/loi.exe',
    args: ['lsp'],
    cwd: 'C:/work',
    env: { LOI_STDLIB_DIR: 'C:/work/lib' },
    stdlib: 'C:/work/lib',
  };
  createClient({ LanguageClient, TransportKind: { stdio: 'stdio' } }, setup, output, watcher);
  assert.equal(seen.id, 'loi');
  assert.deepEqual(seen.server, {
    command: 'C:/loi/loi.exe',
    args: ['lsp'],
    transport: 'stdio',
    options: { cwd: 'C:/work', env: setup.env },
  });
  assert.deepEqual(seen.client.documentSelector, [{ scheme: 'file', language: 'loi' }]);
  assert.deepEqual(seen.client.initializationOptions, { stdlib: 'C:/work/lib' });
  assert.equal(seen.client.outputChannel, output);
  assert.equal(seen.client.synchronize.fileEvents, watcher);
});
