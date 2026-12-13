// Compiler diagnostics for the fallback mode, when no language server runs.
// `loi check --error-format json` prints an array on stderr with 1-based
// lines and byte columns; this module turns that into editor diagnostics.
'use strict';

const fs = require('node:fs');
const path = require('node:path');
const { execFile } = require('node:child_process');
const { argumentsFor } = require('./config');

/// The editor counts UTF-16 code units, the compiler UTF-8 bytes. The editor
/// column of the character at byte offset `bytes` of `line`'s text.
function utf16Column(line, bytes) {
  return Buffer.from(line, 'utf8').subarray(0, bytes).toString('utf8').length;
}

function linesOnDisk() {
  const files = new Map();
  return async (file, line) => {
    if (!files.has(file)) {
      files.set(file, fs.promises.readFile(file, 'utf8').then(
        (text) => text.split(/\r?\n/),
        () => []
      ));
    }
    return (await files.get(file))[line];
  };
}

/// The diagnostics a check printed as JSON, with 0-based lines, 0-based UTF-16
/// columns from `sourceLine(file, line)`, and an optional end position one
/// past the last character. `secondary` locations become related information;
/// help and notes are appended to the message so they reach the Problems panel.
async function parseJsonDiagnostics(items, cwd, sourceLine = linesOnDisk()) {
  const column = async (file, line, byteColumn) => {
    if (!Number.isInteger(byteColumn) || byteColumn < 1) return undefined;
    const text = await sourceLine(file, line);
    return text === undefined ? byteColumn - 1 : utf16Column(text, byteColumn - 1);
  };
  const place = async (item) => {
    if (typeof item.file !== 'string' || !Number.isInteger(item.line) || item.line < 1) {
      return undefined;
    }
    const file = path.resolve(cwd, item.file);
    const line = item.line - 1;
    const start = await column(file, line, item.column);
    return { file, line, column: start ?? 0 };
  };
  const result = [];
  for (const item of items) {
    if (!item || typeof item !== 'object') continue;
    const at = await place(item);
    if (!at) continue;
    let message = String(item.message ?? '');
    if (item.label) message += ` (${item.label})`;
    if (item.help) message += `\nhelp: ${item.help}`;
    if (item.note) message += `\nnote: ${item.note}`;
    const diagnostic = {
      ...at,
      severity: item.severity === 'warning' ? 'warning' : item.severity === 'note' ? 'info' : 'error',
      message,
      related: [],
    };
    if (Number.isInteger(item.end_line) && Number.isInteger(item.end_column)) {
      const endLine = Math.max(at.line, item.end_line - 1);
      // The compiler's end column is 1-based and inclusive; the editor wants
      // the position one past the last character, so pass the byte offset
      // after it to the 1-based `column` helper.
      diagnostic.endLine = endLine;
      diagnostic.endColumn = (await column(at.file, endLine, item.end_column + 1)) ?? at.column;
    }
    for (const secondary of Array.isArray(item.secondary) ? item.secondary : []) {
      const where = secondary && typeof secondary === 'object' ? await place(secondary) : undefined;
      if (where) diagnostic.related.push({ ...where, message: String(secondary.label ?? '') });
    }
    result.push(diagnostic);
  }
  return result;
}

/// The `file:line:column: message` lines of `--error-format short`, used only
/// if a compiler ever prints no JSON array.
function parseShortDiagnostics(output, cwd) {
  const result = [];
  for (const line of output.replace(/\x1b\[[0-9;]*m/g, '').split(/\r?\n/)) {
    const match = /^(.+?):(\d+)(?::(\d+))?: (.*)$/.exec(line);
    if (!match) continue;
    result.push({
      file: path.resolve(cwd, match[1]),
      line: Math.max(0, Number(match[2]) - 1),
      column: match[3] ? Math.max(0, Number(match[3]) - 1) : undefined,
      severity: 'error',
      message: match[4],
      related: [],
    });
  }
  return result;
}

/// The JSON array printed on stdout or stderr, or undefined when there is none.
function jsonArray(text) {
  try {
    const parsed = JSON.parse(text);
    return Array.isArray(parsed) ? parsed : undefined;
  } catch {
    return undefined;
  }
}

/// The failure text of a check that has no source location, without the
/// progress lines a successful check prints.
function failureMessage(output) {
  const lines = output
    .replace(/\x1b\[[0-9;]*m/g, '')
    .split(/\r?\n/)
    .filter((line) => !/^(?:parsed ok|roundtrip ok|typechecked ok)\b/.test(line));
  return lines.join('\n').trim();
}

/// A check of `config`'s entry file: the compiler's error, if any, the text
/// output for the channel, and the arguments it ran with. `loi` writes JSON
/// diagnostics to stderr; a compiler without the flag falls back to short.
function runCompiler(config, spawn = execFile) {
  let child;
  let cancelled = false;
  const run = (args) =>
    new Promise((resolve) => {
      child = spawn(config.compiler, args, {
        cwd: config.cwd,
        timeout: config.timeout,
        maxBuffer: 8 * 1024 * 1024,
        encoding: 'utf8',
        windowsHide: true,
        shell: false,
      }, (error, stdout, stderr) => resolve({ error, stdout, stderr, args }));
    });
  const promise = (async () => {
    const json = await run(argumentsFor('check', config, { diagnostics: 'json' }));
    let items = jsonArray(json.stderr) || jsonArray(json.stdout);
    let short = json;
    if (!items) {
      // The compiler rejected the flag (or is too old): check again in short
      // format. A compiler that did not run at all will not run now either.
      if (cancelled || json.error?.code === 'ENOENT' || json.error?.killed) {
        return { error: json.error, output: [json.stdout, json.stderr].filter(Boolean).join('\n'), args: json.args };
      }
      short = await run(argumentsFor('check', config));
      items = jsonArray(short.stderr) || jsonArray(short.stdout);
    }
    return {
      error: short.error,
      output: [short.stdout, short.stderr].filter(Boolean).join('\n'),
      args: short.args,
      diagnostics: items,
    };
  })();
  return {
    promise,
    cancel() {
      cancelled = true;
      child?.kill();
    },
  };
}

/// Results per checked entry file, so clearing one entry keeps another's
/// errors in a shared import. A result stays until its next check, marked
/// stale once sources change; results that no longer apply are dropped.
class CheckQueue {
  constructor(check, changed) {
    this.check = check;
    this.changed = changed;
    this.jobs = new Map();
    this.results = new Map();
  }

  cancel(key) {
    const job = this.jobs.get(key);
    if (!job) return false;
    clearTimeout(job.timer);
    job.run?.cancel();
    job.finish(false);
    this.jobs.delete(key);
    return true;
  }

  invalidate(cwd) {
    for (const [key, job] of this.jobs) {
      if (!cwd || job.config.cwd === cwd) this.cancel(key);
    }
    for (const [key, result] of this.results) {
      if (!cwd || result.config.cwd === cwd) this.results.delete(key);
    }
    this.changed(this.results);
  }

  stale(cwd) {
    let changed = false;
    for (const [key, job] of this.jobs) {
      if (job.config.cwd === cwd) changed = this.cancel(key) || changed;
    }
    for (const result of this.results.values()) {
      if (result.config.cwd === cwd && !result.stale) result.stale = changed = true;
    }
    if (changed) this.changed(this.results);
  }

  retain(checked) {
    let changed = false;
    for (const key of this.results.keys()) {
      if (!checked(key)) changed = this.results.delete(key);
    }
    if (changed) this.changed(this.results);
  }

  schedule(config, delay = 180) {
    const key = config.file;
    this.cancel(key);
    const scheduled = new Promise((finish) => {
      const job = { config, finish };
      this.jobs.set(key, job);
      job.timer = setTimeout(async () => {
        try {
          job.startedAt = Date.now();
          job.run = this.check(config);
          const result = await job.run.promise;
          if (this.jobs.get(key) !== job) return;
          this.jobs.delete(key);
          this.results.set(key, { config, startedAt: job.startedAt, ...result });
          this.changed(this.results);
          finish(true);
        } catch (error) {
          if (this.jobs.get(key) !== job) return;
          this.jobs.delete(key);
          this.results.set(key, { config, startedAt: job.startedAt, error, output: '' });
          this.changed(this.results);
          finish(true);
        }
      }, delay);
    });
    this.changed(this.results);
    return scheduled;
  }
}

module.exports = {
  utf16Column,
  parseJsonDiagnostics,
  parseShortDiagnostics,
  failureMessage,
  runCompiler,
  CheckQueue,
};
