// Locating the `loi` and `loi-lsp` binaries without requiring absolute paths.
// Kept free of the `vscode` module so it can be exercised with plain Node.
const fs = require("fs");
const os = require("os");
const path = require("path");

function expandVariables(value, workspace, userHome = os.homedir()) {
  if (typeof value !== "string") {
    return value;
  }
  return value
    .replaceAll("${workspaceFolder}", workspace)
    .replaceAll("${workspaceFolderBasename}", path.basename(workspace))
    .replaceAll("${userHome}", userHome);
}

function isFile(candidate) {
  try {
    return fs.statSync(candidate).isFile();
  } catch {
    return false;
  }
}

function isDirectory(candidate) {
  try {
    return fs.statSync(candidate).isDirectory();
  } catch {
    return false;
  }
}

/// On Windows a bare name such as `loi-lsp` is really `loi-lsp.exe`, so try
/// every PATHEXT suffix. A name that already has an extension is used as is.
function fileCandidates(base, platform = process.platform, pathExt = process.env.PATHEXT) {
  if (platform !== "win32" || path.extname(base)) {
    return [base];
  }
  const extensions = (pathExt || ".COM;.EXE;.BAT;.CMD")
    .split(";")
    .map((extension) => extension.trim())
    .filter(Boolean);
  return extensions.map((extension) => base + extension);
}

function firstExisting(candidates) {
  for (const candidate of candidates) {
    if (isFile(candidate)) {
      return candidate;
    }
  }
  return null;
}

/// Windows launched from the Start menu may spell the variable `Path`, and
/// entries copied from a shell profile can be quoted.
function pathEntries(env = process.env) {
  return (env.PATH || env.Path || "")
    .split(path.delimiter)
    .map((entry) => entry.trim().replace(/^"(.*)"$/, "$1"))
    .filter(Boolean);
}

function findOnPath(command, env = process.env) {
  for (const directory of pathEntries(env)) {
    const found = firstExisting(
      fileCandidates(path.join(directory, command), process.platform, env.PATHEXT)
    );
    if (found) {
      return found;
    }
  }
  return null;
}

function toolDirectories(env = process.env) {
  const directories = [];
  if (env.CARGO_HOME) {
    directories.push(path.join(env.CARGO_HOME, "bin"));
  }
  const home = env.USERPROFILE || os.homedir();
  directories.push(path.join(home, ".cargo", "bin"));
  return directories;
}

/// `target/debug` and `target/release` of the workspace and its ancestors, so
/// opening a subdirectory of a checkout still finds the freshly built server.
function workspaceDirectories(workspaces) {
  const directories = [];
  const seen = new Set();
  const add = (directory) => {
    if (!seen.has(directory)) {
      seen.add(directory);
      directories.push(directory);
    }
  };
  for (const workspace of workspaces) {
    let current = path.resolve(workspace);
    for (let level = 0; level < 5; level += 1) {
      add(path.join(current, "target", "debug"));
      add(path.join(current, "target", "release"));
      const parent = path.dirname(current);
      if (parent === current) {
        break;
      }
      current = parent;
    }
    add(workspace);
  }
  return directories;
}

function resolveCommand(command, workspaces, extraDirectories = []) {
  const roots = workspaces.length > 0 ? workspaces : [process.cwd()];
  const expanded = expandVariables(command, roots[0]);
  if (path.isAbsolute(expanded) || expanded.includes("/") || expanded.includes("\\")) {
    for (const root of roots) {
      const base = path.resolve(root, expandVariables(command, root));
      const found = firstExisting(fileCandidates(base));
      if (found) {
        return found;
      }
    }
    return path.resolve(roots[0], expanded);
  }
  const onPath = findOnPath(expanded);
  if (onPath) {
    return onPath;
  }
  for (const directory of [...extraDirectories, ...toolDirectories()]) {
    const found = firstExisting(fileCandidates(path.join(directory, expanded)));
    if (found) {
      return found;
    }
  }
  return expanded;
}

/// A bare compiler name should come from the directory of the server we just
/// found; otherwise a different `loi` earlier on PATH could be paired with it.
function resolveCompiler(command, workspaces, serverCommand) {
  const roots = workspaces.length > 0 ? workspaces : [process.cwd()];
  const expanded = expandVariables(command, roots[0]);
  if (path.isAbsolute(expanded) || expanded.includes("/") || expanded.includes("\\")) {
    return resolveCommand(command, roots);
  }
  if (serverCommand) {
    const sibling = firstExisting(
      fileCandidates(path.join(path.dirname(serverCommand), expanded))
    );
    if (sibling) {
      return sibling;
    }
  }
  const onPath = findOnPath(expanded);
  if (onPath) {
    return onPath;
  }
  for (const directory of toolDirectories()) {
    const found = firstExisting(fileCandidates(path.join(directory, expanded)));
    if (found) {
      return found;
    }
  }
  return expanded;
}

module.exports = {
  expandVariables,
  fileCandidates,
  findOnPath,
  firstExisting,
  isDirectory,
  isFile,
  pathEntries,
  resolveCommand,
  resolveCompiler,
  toolDirectories,
  workspaceDirectories,
};
