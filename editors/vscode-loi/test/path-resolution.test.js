'use strict';

const test = require('node:test');
const assert = require('node:assert');
const path = require('node:path');
const fs = require('node:fs');
const os = require('node:os');
const { fileCandidates, pathEntries, resolveCompiler, workspaceDirectories } = require('../path-resolution');

test('file candidates honor PATHEXT only for bare Windows names', () => {
  assert.deepEqual(fileCandidates('loi', 'win32', '.EXE;.CMD'), ['loi.EXE', 'loi.CMD']);
  assert.deepEqual(fileCandidates('loi.exe', 'win32', '.EXE'), ['loi.exe']);
  assert.deepEqual(fileCandidates('loi', 'linux'), ['loi']);
});

test('quoted PATH entries and the Path spelling are accepted', () => {
  const env = { Path: '"C:\\tools";/usr/bin', PATHEXT: '.EXE' };
  assert.deepEqual(pathEntries(env), ['C:\\tools', '/usr/bin']);
});

test('workspace directories include ancestors so a subfolder finds target/debug', () => {
  const root = path.resolve('/repo');
  const directories = workspaceDirectories([path.join(root, 'examples')]);
  assert.ok(directories.includes(path.join(root, 'examples', 'target', 'debug')));
  assert.ok(directories.includes(path.join(root, 'target', 'debug')));
  assert.ok(directories.includes(path.join(root, 'target', 'release')));
});

test('a bare compiler resolves without a server path', () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'loi-path-'));
  const resolved = resolveCompiler('loi', [folder]);
  assert.equal(typeof resolved, 'string');
  assert.ok(resolved.length > 0);
  fs.rmSync(folder, { recursive: true, force: true });
});
