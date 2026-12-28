//! Validation of option combinations for the `loi` CLI.

use super::*;

pub(crate) fn validate_paths_and_mode(st: &ParseState, mode: &str) {
        let project_command = matches!(
            mode,
            "make" | "fetch" | "update" | "tree" | "remove" | "add"
        );
        if st.paths.is_empty() && !project_command && !(mode == "clean" && st.clean_packages) {
            eprintln!("loi: no input file specified");
            process::exit(2);
        }
        if mode == "make" && !st.paths.is_empty() {
            eprintln!("loi: 'make' does not accept input files");
            process::exit(2);
        }
        if mode == "init" && st.paths.len() != 1 {
            eprintln!("loi: 'init' requires exactly one project name");
            process::exit(2);
        }
        if matches!(mode, "remove" | "add") && st.paths.is_empty() {
            eprintln!("loi: '{}' requires a package name", mode);
            process::exit(2);
        }
        if mode == "remove" && st.paths.len() != 1 {
            eprintln!("loi: 'remove' accepts exactly one package name");
            process::exit(2);
        }

        // Single-file modes only use the first path. `bind` takes a subcommand
        // plus any number of package names.
        if !matches!(
            mode,
            "build" | "test" | "bind" | "update" | "fetch" | "tree"
        ) && st.paths.len() > 1
        {
            eprintln!("loi: '{}' accepts only one input file", mode);
            process::exit(2);
        }
}

pub(crate) fn validate_option_modes_a(st: &ParseState, mode: &str) {
        if st.bind_check && mode != "bind" {
            eprintln!("loi: '--check' is only supported by 'bind generate'");
            process::exit(2);
        }
        if st.clean_packages && mode != "clean" {
            eprintln!("loi: '--packages' is only supported by 'clean'");
            process::exit(2);
        }
        if (!st.features.is_empty() || st.no_default_features)
            && !matches!(mode, "build" | "gen" | "check" | "make" | "test")
        {
            eprintln!(
                "loi: '--feature' and '--no-default-features' are only supported by 'build', 'gen', 'check', 'make' and 'test'"
            );
            process::exit(2);
        }

        if st.output.is_some() && !matches!(mode, "gen" | "build" | "clean") {
            eprintln!("loi: '-o' is only supported by 'gen', 'build' and 'clean'");
            process::exit(2);
        }
        if st.obj_dir.is_some() && mode != "build" {
            eprintln!("loi: '--obj-dir' is only supported by 'build'");
            process::exit(2);
        }
        if st.build_kind.is_some() && mode != "build" {
            eprintln!("loi: '--emit' is only supported by 'build'");
            process::exit(2);
        }
        if st.profile.is_some() && mode != "build" {
            eprintln!("loi: '--debug' and '--release' are only supported by 'build'");
            process::exit(2);
        }
        if st.rebuild && mode != "build" {
            eprintln!("loi: '--rebuild' is only supported by 'build'");
            process::exit(2);
        }
        if (st.explain || st.graph || st.why.is_some()) && mode != "build" {
            eprintln!("loi: '--explain', '--graph' and '--why' are only supported by 'build'");
            process::exit(2);
        }
        if st.emit_c.is_some() && mode != "build" {
            eprintln!("loi: '--emit-c' is only supported by 'build'");
            process::exit(2);
        }
        if st.emit_h.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--emit-h' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if st.arena_size.is_some() && mode != "build" {
            eprintln!("loi: '--arena-size' is only supported by 'build'");
            process::exit(2);
        }
        if st.emit_ir.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--emit-ir' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if st.emit_llvm_ir.is_some() && mode != "gen" {
            eprintln!("loi: '--emit-llvm-ir' is only supported by 'gen'");
            process::exit(2);
        }
        if st.backend.is_some() && mode != "build" {
            eprintln!("loi: '--backend' is only supported by 'build'");
            process::exit(2);
        }
}

pub(crate) fn validate_option_modes_b(st: &ParseState, mode: &str) {
        if st.target.is_some() && !matches!(mode, "build" | "check" | "gen") {
            eprintln!("loi: '--target' is only supported by 'build', 'check' and 'gen'");
            process::exit(2);
        }
        if st.source_map.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--source-map' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if !st.cc_flags.is_empty() && mode != "build" {
            eprintln!("loi: '--cc-flag' is only supported by 'build'");
            process::exit(2);
        }
        if !st.c_sources.is_empty() && mode != "build" {
            eprintln!("loi: '--c-source' is only supported by 'build'");
            process::exit(2);
        }
        if st.auto_c_source && mode != "build" {
            eprintln!("loi: '--auto-c-source' is only supported by 'build'");
            process::exit(2);
        }
        if !st.lib_dirs.is_empty()
            && !matches!(
                mode,
                "check" | "gen" | "build" | "complete" | "semantic-info"
            )
        {
            eprintln!(
                "loi: '--lib-dir' is only supported by 'check', 'gen', 'build', 'complete' and 'semantic-info'"
            );
            process::exit(2);
        }
        if (st.line.is_some() || st.column.is_some())
            && !matches!(mode, "complete" | "lsp-info" | "semantic-info")
        {
            eprintln!(
                "loi: '--line' and '--column' are only supported by 'complete', 'lsp-info' and 'semantic-info'"
            );
            process::exit(2);
        }
}

pub(crate) fn validate_kind_mode(st: &ParseState, mode: &str) {
        if mode == "complete" && (st.line.is_none() || st.column.is_none()) {
            eprintln!("loi: 'complete' requires both '--line' and '--column'");
            process::exit(2);
        }
        if st.kind.is_some() && !matches!(mode, "lsp-info" | "semantic-info") {
            eprintln!("loi: '--kind' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if st.uri.is_some() && !matches!(mode, "lsp-info" | "semantic-info") {
            eprintln!("loi: '--uri' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if st.buffer.is_some() && mode != "semantic-info" {
            eprintln!("loi: '--buffer' is only supported by 'semantic-info'");
            process::exit(2);
        }
        if st.new_name.is_some() && mode != "lsp-info" {
            eprintln!("loi: '--new-name' is only supported by 'lsp-info'");
            process::exit(2);
        }
        if matches!(mode, "lsp-info" | "semantic-info") {
            let Some(kind_value) = st.kind.as_deref() else {
                eprintln!("loi: '{mode}' requires '--kind'");
                process::exit(2);
            };
            if mode == "semantic-info" && kind_value == "completion" {
                if st.line.is_none() || st.column.is_none() {
                    eprintln!(
                        "loi: 'semantic-info --kind completion' requires both '--line' and '--column'"
                    );
                    process::exit(2);
                }
            } else {
                let parsed_kind = loi::InfoKind::parse(kind_value).unwrap_or(loi::InfoKind::Hover);
                let needs_position = !matches!(
                    parsed_kind,
                    loi::InfoKind::DocumentSymbol
                        | loi::InfoKind::SemanticTokens
                        | loi::InfoKind::FoldingRange
                        | loi::InfoKind::InlayHint
                        | loi::InfoKind::CodeLens
                );
                if needs_position && (st.line.is_none() || st.column.is_none()) {
                    eprintln!(
                        "loi: '{mode} --kind {kind_value}' requires both '--line' and '--column'"
                    );
                    process::exit(2);
                }
                if matches!(parsed_kind, loi::InfoKind::Rename) && st.new_name.is_none() {
                    eprintln!("loi: '{mode} --kind rename' requires '--new-name'");
                    process::exit(2);
                }
            }
        }
}

pub(crate) fn validate_multi_output(st: &ParseState, mode: &str) {
        // Multi-object builds (several inputs or an explicit object directory)
        // need an explicit output name instead of defaulting to ./a.out.
        if mode == "build" && st.output.is_none() && (st.paths.len() > 1 || st.obj_dir.is_some()) {
            eprintln!("loi: multi-file build requires '-o OUTPUT'");
            process::exit(2);
        }
}
