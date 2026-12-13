'use strict';

const test = require('node:test');
const assert = require('node:assert');
const path = require('node:path');
const {
  utf16Column,
  parseJsonDiagnostics,
  parseShortDiagnostics,
  failureMessage,
} = require('../diagnostics');

const cwd = process.cwd();

// The JSON `loi check --error-format json` prints: 1-based lines, 1-based
// inclusive byte columns in the compiler's own coordinates.
const items = [
  {
    severity: 'error',
    message: "expected '{', found '->'",
    file: 'main.loi',
    line: 3,
    column: 11,
    end_line: 3,
    end_column: 12,
  },
  {
    severity: 'warning',
    message: 'unused binding',
    file: 'main.loi',
    line: 5,
    column: 3,
    end_line: 5,
    end_column: 6,
    secondary: [{ file: 'main.loi', line: 1, column: 6, end_line: 1, end_column: 10, label: 'declared here' }],
    help: 'prefix it with _',
  },
];

const source = [
  '// a comment',
  'flow main() {',
  "  let x = -> 1",
  '',
  '  let y = 2',
  '}',
];

test('json diagnostics become 0-based editor positions', async () => {
  const parsed = await parseJsonDiagnostics(items, cwd, async (file, line) =>
    file === path.resolve(cwd, 'main.loi') ? source[line] : undefined
  );
  assert.equal(parsed.length, 2);
  assert.deepEqual(
    { line: parsed[0].line, column: parsed[0].column, endLine: parsed[0].endLine, endColumn: parsed[0].endColumn },
    { line: 2, column: 10, endLine: 2, endColumn: 12 }
  );
  assert.equal(parsed[0].message, "expected '{', found '->'");
  assert.equal(parsed[1].severity, 'warning');
  assert.match(parsed[1].message, /help: prefix it with _/);
  assert.equal(parsed[1].related.length, 1);
  assert.equal(parsed[1].related[0].message, 'declared here');
});

test('byte columns map to utf16 columns', async () => {
  const text = '  "café" 😀 x';
  const line = '  "café" 😀 x';
  const bytes = Buffer.byteLength(line.slice(0, 12), 'utf8');
  assert.equal(utf16Column(line, bytes), 12);
  assert.equal(utf16Column(text, 0), 0);
});

test('short diagnostics parse to 0-based positions', () => {
  const parsed = parseShortDiagnostics('main.loi:3:5: unknown name `x`\n', cwd);
  assert.equal(parsed.length, 1);
  assert.deepEqual(
    { file: parsed[0].file, line: parsed[0].line, column: parsed[0].column, message: parsed[0].message },
    { file: path.resolve(cwd, 'main.loi'), line: 2, column: 4, message: 'unknown name `x`' }
  );
});

test('failure text drops progress lines', () => {
  assert.equal(
    failureMessage('parsed ok\nroundtrip ok\ntypechecked ok\ncc: command not found\n'),
    'cc: command not found'
  );
});
