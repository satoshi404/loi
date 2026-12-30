//! Linker invocation, C symbol scanning and link errors.

use super::*;

/// An `extern flow` declaration emitted by the C backend as a foreign symbol.
#[derive(Clone)]
pub(crate) struct ExternFlow {
    pub(crate) c_symbol: String,
    pub(crate) display_name: String,
    pub(crate) file: String,
    pub(crate) source: String,
    pub(crate) span: loi::Span,
    pub(crate) help: String,
}

/// The data needed to translate linker undefined-symbol errors back into
/// diagnostics on Loi `extern flow` declarations.
pub(crate) struct LinkContext {
    pub(crate) extern_flows: Vec<ExternFlow>,
    pub(crate) options: DiagnosticOptions,
}

/// Collect every `extern flow` in `source` and in the files it imports,
/// keeping the source text and file name of each declaration so diagnostics can
/// point at the right file even when it was imported.
pub(crate) fn collect_extern_flows(
    source: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
) -> Vec<ExternFlow> {
    let mut visited = HashSet::new();
    let mut found = Vec::new();
    collect_extern_flows_from(source, path, lib_dirs, &mut visited, &mut found);
    found
}

pub(crate) fn collect_extern_flows_from_units(
    units: &[(PathBuf, HashSet<String>, String)],
    lib_dirs: &[PathBuf],
) -> Vec<ExternFlow> {
    let mut visited = HashSet::new();
    let mut found = Vec::new();
    for (path, _, source) in units {
        collect_extern_flows_from(source, path, lib_dirs, &mut visited, &mut found);
    }
    found
}

pub(crate) fn collect_extern_flows_from(
    source: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
    visited: &mut HashSet<PathBuf>,
    found: &mut Vec<ExternFlow>,
) {
    if !visited.insert(canonical_key(path)) {
        return;
    }
    let Ok(program) = parse_source_program(source, path) else {
        return;
    };
    for item in program.items {
        if let loi::Item::Import(import) = &item {
            // Use the same file resolution as the loader so a logical import
            // cannot hide an `extern flow` from the linker diagnostic.
            if loi::attributes::cfg_is_definitely_inactive(
                &import.attributes,
                loi::attributes::active_cfg(),
            ) {
                continue;
            }
            if let Ok(targets) = loi::imports::resolve_import_with(import, path, lib_dirs) {
                for target in targets {
                    if let Ok(child_source) = fs::read_to_string(&target.path) {
                        collect_extern_flows_from(
                            &child_source,
                            &target.path,
                            lib_dirs,
                            visited,
                            found,
                        );
                    }
                }
            }
            continue;
        }
        let loi::Item::Function(decl) = &item else {
            continue;
        };
        if !decl.external {
            continue;
        }
        let c_symbol = decl.link_name.clone().unwrap_or_else(|| decl.name.clone());
        // Library bindings spell their foreign flows with a `loi_` prefix to
        // avoid clashing with C names. Show the Loi-facing name to the user.
        let display_name = decl
            .name
            .strip_prefix("loi_")
            .unwrap_or(&decl.name)
            .to_string();
        let help = shim_help(path, &c_symbol)
            .unwrap_or_else(|| "pass the C file that defines it with --c-source FILE".to_string());
        found.push(ExternFlow {
            c_symbol,
            display_name,
            file: path.display().to_string(),
            source: source.to_string(),
            span: decl.span,
            help,
        });
    }
}

/// Find the C shim that defines an `extern flow`'s symbol.
///
/// A flat library keeps `<stem>_shim.c` beside its Loi source. A package keeps
/// its shim at the package root, which may be an ancestor of the file that
/// declares the extern; the single manual wrapper `ffi_wrap.c` also lives at
/// that root. These are explicit filesystem conventions: there is no global
/// search path, and a candidate must actually define the C symbol.
pub(crate) fn shim_help(path: &Path, c_symbol: &str) -> Option<String> {
    let mut adjacent = path.file_stem()?.to_os_string();
    adjacent.push("_shim.c");
    let adjacent = path.with_file_name(adjacent);
    let mut fallback = None;
    if adjacent.is_file() {
        if shim_defines(&adjacent, c_symbol) {
            return Some(shim_hint(&adjacent));
        }
        fallback = Some(adjacent);
    }
    for dir in path.ancestors().skip(1) {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut candidates = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|candidate| {
                candidate
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with("_shim.c") || name == "ffi_wrap.c")
            })
            .collect::<Vec<_>>();
        candidates.sort();
        for candidate in candidates {
            if shim_defines(&candidate, c_symbol) {
                return Some(shim_hint(&candidate));
            }
        }
    }
    fallback.map(|shim| shim_hint(&shim))
}

pub(crate) fn shim_defines(path: &Path, c_symbol: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|source| c_defines_function(&source, c_symbol))
}

/// True when `source` contains a C function definition for `symbol`.
///
/// Inactive preprocessor branches and `#define` lines are blanked first, then
/// comments and string/character literals. The remaining scan is deliberately
/// small: it recognises `name(...) <decorations> { ... }`, where decorations are
/// attributes or qualifiers between the parameter list and the body. It is
/// enough for vendored shims and conservative enough not to select a shim from
/// prose, a macro or disabled code.
pub(crate) fn c_defines_function(source: &str, symbol: &str) -> bool {
    let sanitized = blank_c_comments_and_literals(&active_c_source(source));
    let bytes = sanitized.as_bytes();
    let needle = symbol.as_bytes();
    if needle.is_empty() {
        return false;
    }
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        let before_ok = index == 0 || !is_c_ident_byte(bytes[index - 1]);
        let after = index + needle.len();
        let after_ok = after == bytes.len() || !is_c_ident_byte(bytes[after]);
        if before_ok && after_ok && &bytes[index..after] == needle {
            let mut cursor = after;
            skip_c_whitespace(bytes, &mut cursor);
            if skip_c_parens(bytes, &mut cursor) {
                skip_c_decorations(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b'{') {
                    return true;
                }
            }
        }
        index += 1;
    }
    false
}

pub(crate) fn is_c_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

pub(crate) fn skip_c_whitespace(bytes: &[u8], cursor: &mut usize) {
    while bytes.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
}

/// Skip a balanced parenthesised group, leaving `cursor` after the `)`.
pub(crate) fn skip_c_parens(bytes: &[u8], cursor: &mut usize) -> bool {
    if bytes.get(*cursor) != Some(&b'(') {
        return false;
    }
    let mut depth = 0usize;
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    *cursor += 1;
                    return true;
                }
            }
            _ => {}
        }
        *cursor += 1;
    }
    false
}

/// Skip a balanced `[[...]]` C attribute, leaving `cursor` after `]]`.
pub(crate) fn skip_c_attributes(bytes: &[u8], cursor: &mut usize) -> bool {
    if bytes.get(*cursor) != Some(&b'[') {
        return false;
    }
    let mut depth = 0usize;
    while let Some(byte) = bytes.get(*cursor) {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    *cursor += 1;
                    return true;
                }
            }
            _ => {}
        }
        *cursor += 1;
    }
    false
}

/// Skip attributes and qualifiers between `)` and `{`.
///
/// An identifier followed by a balanced group (`__attribute__((weak))`) or a
/// `[[...]]` attribute is treated as a decoration; a few known qualifiers are
/// accepted without one. Unknown bare identifiers stop the scan so a later
/// block is not mistaken for this function's body.
pub(crate) fn skip_c_decorations(bytes: &[u8], cursor: &mut usize) {
    loop {
        skip_c_whitespace(bytes, cursor);
        if bytes.get(*cursor) == Some(&b'{') {
            return;
        }
        if bytes.get(*cursor) == Some(&b'[') {
            if !skip_c_attributes(bytes, cursor) {
                return;
            }
            continue;
        }
        let start = *cursor;
        if !bytes
            .get(start)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            return;
        }
        while bytes
            .get(*cursor)
            .is_some_and(|byte| is_c_ident_byte(*byte))
        {
            *cursor += 1;
        }
        let mut probe = *cursor;
        skip_c_whitespace(bytes, &mut probe);
        if bytes.get(probe) == Some(&b'(') {
            *cursor = probe;
            if !skip_c_parens(bytes, cursor) {
                *cursor = start;
                return;
            }
            continue;
        }
        let qualifier = &bytes[start..*cursor];
        if matches!(
            qualifier,
            b"const"
                | b"volatile"
                | b"restrict"
                | b"noexcept"
                | b"throw"
                | b"_Noreturn"
                | b"__cdecl"
                | b"__stdcall"
                | b"__fastcall"
        ) {
            continue;
        }
        *cursor = start;
        return;
    }
}

/// Blank preprocessor lines that cannot contribute a definition.
///
/// `#define` lines are hidden so a function-like macro name is not mistaken for
/// a C function. `#if 0` branches (with nested conditionals and `#else`) are
/// hidden; other conditional branches are kept conservatively because the
/// scanner does not evaluate arbitrary preprocessor expressions.
pub(crate) fn active_c_source(source: &str) -> String {
    #[derive(Clone, Copy)]
    struct CondState {
        parent: bool,
        branch: bool,
        taken: bool,
    }

    pub(crate) fn condition_after(keyword: &str, directive: &str) -> bool {
        let expression = directive
            .strip_prefix(keyword)
            .unwrap_or("")
            .split("//")
            .next()
            .unwrap_or("")
            .trim();
        !expression.is_empty() && expression != "0" && expression != "false"
    }

    let mut out = String::with_capacity(source.len());
    let mut stack: Vec<CondState> = Vec::new();
    let mut active = true;
    for line in source.split_inclusive('\n') {
        let directive = line.trim_start().strip_prefix('#').map(str::trim_start);
        let keyword = directive.and_then(|text| text.split_whitespace().next());
        match keyword {
            Some("if") | Some("ifdef") | Some("ifndef") => {
                let condition = match keyword {
                    Some("if") => directive.is_some_and(|text| condition_after("if", text)),
                    _ => true,
                };
                let branch = active && condition;
                stack.push(CondState {
                    parent: active,
                    branch,
                    taken: branch,
                });
                active = branch;
                out.push_str(&blank_c_line(line));
            }
            Some("elif") => {
                if let Some(state) = stack.last_mut() {
                    let condition = directive.is_some_and(|text| condition_after("elif", text));
                    let branch = state.parent && !state.taken && condition;
                    state.branch = branch;
                    state.taken |= branch;
                    active = state.parent && state.branch;
                }
                out.push_str(&blank_c_line(line));
            }
            Some("else") => {
                if let Some(state) = stack.last_mut() {
                    state.branch = state.parent && !state.taken;
                    state.taken = true;
                    active = state.parent && state.branch;
                }
                out.push_str(&blank_c_line(line));
            }
            Some("endif") => {
                stack.pop();
                active = stack
                    .last()
                    .is_none_or(|state| state.parent && state.branch);
                out.push_str(&blank_c_line(line));
            }
            Some("define") if active => out.push_str(&blank_c_line(line)),
            _ if !active => out.push_str(&blank_c_line(line)),
            _ => out.push_str(line),
        }
    }
    out
}

pub(crate) fn blank_c_line(line: &str) -> String {
    line.chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

pub(crate) fn blank_c_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                out.push_str("  ");
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    out.push(' ');
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                out.push_str("  ");
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    out.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                }
                if index + 1 < bytes.len() {
                    out.push_str("  ");
                    index += 2;
                }
            }
            quote @ (b'"' | b'\'') => {
                out.push(' ');
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        out.push_str("  ");
                        index += 2;
                        continue;
                    }
                    if bytes[index] == quote {
                        out.push(' ');
                        index += 1;
                        break;
                    }
                    out.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                }
            }
            byte => {
                out.push(byte as char);
                index += 1;
            }
        }
    }
    out
}

pub(crate) fn shim_hint(path: &Path) -> String {
    format!(
        "this library ships a C shim: build with --c-source {}",
        path.display()
    )
}

/// Name every CLI flag that requested C sources, in a stable order.
pub(crate) fn link_flag_names(c_sources: &[PathBuf], auto: bool) -> String {
    let mut flags = Vec::new();
    if !c_sources.is_empty() {
        flags.push("'--c-source'");
    }
    if auto {
        flags.push("'--auto-c-source'");
    }
    flags.join(" and ")
}

/// Add shim files discovered from imported packages to explicit `--c-source`
/// inputs. Explicit order is preserved and discovered files are deduplicated by
/// canonical path so the same shim is never compiled twice. The first defining
/// candidate wins for one declaring file (adjacent before package root), but
/// two different packages claiming the same C symbol are an ambiguity error
/// instead of a linker duplicate-symbol failure.
pub(crate) fn with_auto_c_sources(
    explicit: &[PathBuf],
    auto: bool,
    extern_flows: &[ExternFlow],
    lib_dirs: &[PathBuf],
    options: DiagnosticOptions,
) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    let mut seen_canonical = HashSet::new();
    let mut seen_content = HashSet::new();
    for source in explicit {
        let key = canonical_key(source);
        let content_key = fs::read(source)
            .ok()
            .map(|bytes| Sha256::digest(&bytes).to_vec())
            .unwrap_or_else(|| key.as_os_str().as_encoded_bytes().to_vec());
        if seen_canonical.insert(key) && seen_content.insert(content_key) {
            sources.push(source.clone());
        }
    }
    if auto {
        let mut discovered = Vec::new();
        let mut chosen: HashMap<String, PathBuf> = HashMap::new();
        for flow in extern_flows {
            let declaring_file = Path::new(&flow.file);
            let mut selected = None;
            for candidate in loi::imports::shim_candidates_with(declaring_file, lib_dirs) {
                if candidate.is_file() && shim_defines(&candidate, &flow.c_symbol) {
                    selected = Some(candidate);
                    break;
                }
            }
            let Some(candidate) = selected else {
                continue;
            };
            if let Some(existing) = chosen.get(&flow.c_symbol) {
                if canonical_key(existing) != canonical_key(&candidate) {
                    let candidates = [
                        existing.display().to_string(),
                        candidate.display().to_string(),
                    ]
                    .join(", ");
                    let diagnostic = loi::Diagnostic::from_error(
                        format!(
                            "ambiguous C shim for extern flow '{}' (C symbol '{}')",
                            flow.display_name, flow.c_symbol
                        ),
                        flow.span,
                    )
                    .with_label("two imported packages define this symbol")
                    .with_help(format!(
                        "candidates: {candidates}; import one package or pass --c-source FILE explicitly"
                    ));
                    report_one_diagnostic(Path::new(&flow.file), &flow.source, diagnostic, options);
                }
            } else {
                chosen.insert(flow.c_symbol.clone(), candidate.clone());
            }
            discovered.push(candidate);
        }
        discovered.sort();
        for candidate in discovered {
            let canon_key = canonical_key(&candidate);
            // Deduplicate by content hash to catch byte-identical C sources at
            // different paths.
            let content_key = fs::read(&candidate)
                .ok()
                .map(|bytes| sha2::Sha256::digest(&bytes).to_vec())
                .unwrap_or_else(|| canon_key.as_os_str().as_encoded_bytes().to_vec());
            if seen_canonical.insert(canon_key) && seen_content.insert(content_key) {
                sources.push(candidate);
            }
        }
    }
    sources
}

/// The symbol named by a linker "undefined reference"/"undefined symbol" line.
pub(crate) fn undefined_symbol(line: &str) -> Option<&str> {
    if let Some((_, rest)) = line.split_once("undefined reference to `") {
        return rest.split_once('\'').map(|(symbol, _)| symbol);
    }
    if let Some((_, rest)) = line.split_once("undefined symbol: ") {
        return rest
            .split_whitespace()
            .next()
            .map(|symbol| symbol.trim_start_matches('_'));
    }
    None
}

/// Turn undefined foreign symbols into source diagnostics, then print the
/// remaining linker output verbatim. Unknown symbols keep the raw behavior.
pub(crate) fn report_link_failure(stderr: &str, context: &LinkContext) {
    let mut sourced = Vec::new();
    let mut remaining = Vec::new();
    let mut mapped_symbols = HashSet::new();
    for line in stderr.lines() {
        let flow = undefined_symbol(line).and_then(|symbol| {
            context
                .extern_flows
                .iter()
                .find(|flow| flow.c_symbol == symbol)
        });
        if let Some(flow) = flow {
            if !mapped_symbols.insert(flow.c_symbol.as_str()) {
                continue;
            }
            let diagnostic = loi::Diagnostic::error(
                format!(
                    "extern flow '{}' (C symbol '{}') is not defined by any linked C source",
                    flow.display_name, flow.c_symbol
                ),
                flow.span,
            )
            .with_help(flow.help.clone());
            sourced.push(loi::diagnostic::SourcedDiagnostic {
                diagnostic,
                source: flow.source.clone(),
                file: flow.file.clone(),
            });
        } else {
            remaining.push(line);
        }
    }

    if sourced.is_empty() {
        eprint!("{stderr}");
        return;
    }
    eprint!(
        "{}",
        loi::diagnostic::render_sourced(
            &sourced,
            context.options.format,
            context.options.color.resolve()
        )
    );
    if !remaining.is_empty() {
        eprintln!("{}", remaining.join("\n"));
    }
}

/// Run the linker with captured output so undefined `extern flow` symbols can
/// be explained at their Loi declaration instead of surfacing as raw `ld` text.
pub(crate) fn run_c_link(compiler: &Tool, command: &mut Command, context: &LinkContext) -> bool {
    use std::io::Write as _;

    match command.output() {
        Ok(output) => {
            let _ = std::io::stdout().write_all(&output.stdout);
            if output.status.success() {
                let _ = std::io::stderr().write_all(&output.stderr);
                true
            } else {
                report_link_failure(&String::from_utf8_lossy(&output.stderr), context);
                false
            }
        }
        Err(error) => {
            eprintln!(
                "loi: failed to run C compiler/linker '{}': {error}",
                compiler.program.to_string_lossy()
            );
            false
        }
    }
}

pub(crate) fn run_tool(tool: &Tool, description: &str, command: &mut Command) -> bool {
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(_) => false,
        Err(error) => {
            eprintln!(
                "loi: failed to run {description} '{}': {error}",
                tool.program.to_string_lossy()
            );
            false
        }
    }
}
