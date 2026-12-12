# Loi Package Manager

The Loi package manager provides dependency management for Loi projects. It is built around the existing module resolver and build graph, feeding resolved package roots into the import system without a second resolver.

## Core Concepts

### Manifest (`loi.zon`)
The project manifest declares dependencies with their sources:

```toml
name = "myapp"
version = "0.1.0"

[dependencies.mylib]
path = "../mylib"          # local path dependency

[dependencies.glib]
git = "https://github.com/user/glib"
branch = "main"            # git dependency

[dependencies.urlib]
url = "https://example.com/urlib.tar.gz"
integrity = "sha256-..."      # URL dependency
```

### Lockfile (`loi.lock`)
Records exact versions and sources for reproducible builds. Always TOML format despite the `.lock` extension.

### Sources
- **Local path**: Directory on disk (never copied, edits observed immediately)
- **Git**: Remote or local repository (cloned as bare mirror, worktrees for specific revisions)
- **URL**: Tarball download (cached, integrity verified)

## CLI Commands

| Command | Description |
|---------|-------------|
| `loi init NAME` | Create new project with `src/`, `build.loi`, `loi.zon`, `loi.lock`, `output/` |
| `loi add <name> [--path PATH] [--git URL] [--branch BRANCH] [--tag TAG] [--rev REV] [--subdir SUBDIR] [--build]` | Add dependency to manifest and fetch |
| `loi remove <name>` | Remove dependency from manifest, lockfile, and cache |
| `loi update [PKG...]` | Refresh lockfile entries (all if no names given) |
| `loi fetch` | Resolve all dependencies and write lockfile without building |
| `loi tree` | Print locked dependency graph |
| `loi clean --packages` | Remove package cache (`.loi/packages`) |

## Build Integration

### `loi make`
1. Reads `build.loi` and runs the declarative build plan
2. `runner::make` spawns `loi build` for each target
3. Package resolution runs in `augment_lib_dirs_with_packages` before loading modules
4. Package library roots (`<root>`, `<root>/src`, `<root>/lib`) added to import search paths
5. Package build config (`include_dirs`, `libs`, `cc_flags`, etc.) merged into target config

### `loi build` (single-file)
- Calls `augment_lib_dirs_with_packages` for package roots
- Does not run package fetch automatically (use `loi fetch` first)

## Declarative Build API (`build::package`)

```loi
import build::model
import build::package

open flow main => i32 {
    protect {
        mut project: model::Project
        model::project("myapp", -> project)
        
        # Add local package root
        build::package::local(<-> project, "mylib", "../mylib")
        
        # Select fetched git package root
        build::package::git(<-> project, "glib", "https://...", "main")
        
        # Copy package's build config onto target
        build::package::link(<-> project, app_index, "mylib")
    }
}
```

**Important**: `build::package::local` and `git` add packages to `project.packages` for use with `link`. Manifest dependencies are resolved separately by the package manager and do not appear in `project.packages` unless explicitly added via these APIs.

## Package Resolution

1. **Root dependencies** from `loi.zon` are resolved first
2. **Transitive dependencies** discovered by reading each package's `loi.zon`
3. **Lockfile reuse**: If a locked version satisfies the spec and matches the source, cache is reused
4. **Local paths**: Never copied; the source directory is used directly
5. **Cycle detection**: Reports cycles with full path

## Cache Structure

```
.loi/packages/
├── git/           # bare git mirrors (content-addressed by URL hash)
├── worktrees/     # checked-out revisions (content-addressed by URL+rev)
├── installed/     # installed packages (name-version directories)
├── url/           # downloaded tarballs
└── index.json     # cache metadata (persisted on drop)
```

## Error Handling

| Error | Cause |
|-------|-------|
| Cyclic dependency | Dependency graph contains a cycle |
| Missing local path | Path dependency doesn't exist |
| Version conflict | Two dependencies require incompatible versions |
| Lockfile missing transitive dep | Lock entry references unknown dependency |
| Git branch not found | Specified branch/tag/rev doesn't exist |

## Design Decisions

- **No second resolver**: Package manager feeds roots to existing import resolver
- **TOML serialization**: `loi.zon`/`loi.lock` are TOML despite names (ZON parser not implemented)
- **Manifest validation**: Local paths allow `../` and `file://` for development
- **Git branch resolution**: Accepts `refs/remotes/origin/<branch>`, `refs/heads/<branch>`, bare name
- **Lockfile pruning**: Unreachable entries removed on each resolve
- **Build config**: Currently empty from manifest; C libraries use `bindings.json` + `.a` linking

## Testing

Tests use temporary local Git repositories only (no public internet):
```bash
cargo test --test packages
cargo test --test cli tree fetch update remove
```