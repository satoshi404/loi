//! Option flag parsers for the `loi` CLI.
//!
//! Each function handles one group of flags of `Options::parse`.

use super::*;

pub(crate) fn parse_output_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "-o" | "--output" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '{}' requires a path", args[*index - 1]);
                process::exit(2);
            };
            if st.output.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: output path specified more than once");
                process::exit(2);
            }
        }
        "--obj-dir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--obj-dir' requires a path");
                process::exit(2);
            };
            if st.obj_dir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: object directory specified more than once");
                process::exit(2);
            }
        }
        "--emit" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit' requires 'exe', 'obj' or 'lib'");
                process::exit(2);
            };
            let Some(emit_kind) = BuildKind::parse(value) else {
                eprintln!("loi: unknown emit kind '{value}' (expected 'exe', 'obj' or 'lib')");
                process::exit(2);
            };
            if st.build_kind.replace(emit_kind).is_some() {
                eprintln!("loi: emit kind specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_profile_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "-g" | "--debug" => {
            if st.profile.replace(BuildProfile::Debug).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--release" => {
            if st.profile.replace(BuildProfile::Release).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--profile" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!(
                    "loi: '--profile' requires a level (debug, release, size, o0..o3, os, oz)"
                );
                process::exit(2);
            };
            let parsed = match value.as_str() {
                "debug" => BuildProfile::Debug,
                "release" => BuildProfile::Release,
                "size" => BuildProfile::Size,
                "o0" | "0" => BuildProfile::O0,
                "o1" | "1" => BuildProfile::O1,
                "o2" | "2" => BuildProfile::O2,
                "o3" | "3" => BuildProfile::O3,
                "os" => BuildProfile::Os,
                "oz" => BuildProfile::Oz,
                _ => {
                    eprintln!("loi: unknown profile '{value}'");
                    process::exit(2);
                }
            };
            if st.profile.replace(parsed).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O" | "--opt" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '-O' requires a level (0,1,2,3,s,z)");
                process::exit(2);
            };
            let parsed = match value.as_str() {
                "0" => BuildProfile::O0,
                "1" => BuildProfile::O1,
                "2" => BuildProfile::O2,
                "3" => BuildProfile::O3,
                "s" => BuildProfile::Os,
                "z" => BuildProfile::Oz,
                _ => {
                    eprintln!("loi: unknown optimization level '{value}'");
                    process::exit(2);
                }
            };
            if st.profile.replace(parsed).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--rebuild" => st.rebuild = true,
        _ => return false,
    }
    true
}

pub(crate) fn parse_profile_shorthand(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "-O0" => {
            if st.profile.replace(BuildProfile::O0).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O1" => {
            if st.profile.replace(BuildProfile::O1).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O2" => {
            if st.profile.replace(BuildProfile::O2).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O3" => {
            if st.profile.replace(BuildProfile::O3).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-Os" => {
            if st.profile.replace(BuildProfile::Os).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-Oz" => {
            if st.profile.replace(BuildProfile::Oz).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_emit_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--emit-c" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-c' requires a path");
                process::exit(2);
            };
            if st.emit_c.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: generated C path specified more than once");
                process::exit(2);
            }
        }
        "--emit-h" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-h' requires a path");
                process::exit(2);
            };
            if st.emit_h.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: header path specified more than once");
                process::exit(2);
            }
        }
        "--arena-size" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--arena-size' requires a value");
                process::exit(2);
            };
            let parsed: u64 = match value.parse() {
                Ok(v) => v,
                Err(_) => {
                    eprintln!("loi: invalid arena size '{value}'");
                    process::exit(2);
                }
            };
            if st.arena_size.replace(parsed).is_some() {
                eprintln!("loi: arena size specified more than once");
                process::exit(2);
            }
        }
        "--source-map" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--source-map' requires a path");
                process::exit(2);
            };
            if st.source_map.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: source map path specified more than once");
                process::exit(2);
            }
        }
        "--emit-ir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-ir' requires a path");
                process::exit(2);
            };
            if st.emit_ir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: IR output path specified more than once");
                process::exit(2);
            }
        }
        "--emit-llvm-ir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-llvm-ir' requires a path");
                process::exit(2);
            };
            if st.emit_llvm_ir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: LLVM IR output path specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_backend_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "--backend" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--backend' requires 'c', 'llvm', 'wasm' or 'tcc'");
                process::exit(2);
            };
            if value != "c"
                && value != "llvm"
                && value != "tcc"
                && value != "auto"
                && value != "wasm"
            {
                eprintln!(
                    "loi: unknown backend '{value}' (expected 'c', 'llvm', 'wasm', 'tcc' or 'auto')"
                );
                process::exit(2);
            }
            if st.backend.replace(value.clone()).is_some() {
                eprintln!("loi: backend specified more than once");
                process::exit(2);
            }
        }
        "--target" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--target' requires a value (e.g. wasm32-wasi)");
                process::exit(2);
            };
            if st.target.replace(value.clone()).is_some() {
                eprintln!("loi: target specified more than once");
                process::exit(2);
            }
        }
        // TODO(asm): evoluir o backend x86-64 e reabilitar `--emit-asm`;
        // o rascunho atual não gera código executável.
        "--emit-asm" => {
            eprintln!(
                "loi: '--emit-asm' is disabled: the x86-64 assembly backend is an unfinished draft and does not generate runnable code; use 'loi gen' or '--emit-c' and compile the result with cc"
            );
            process::exit(2);
        }
        "--cc-flag" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--cc-flag' requires a value");
                process::exit(2);
            };
            st.cc_flags.push(value.clone());
        }
        "--c-source" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--c-source' requires a path");
                process::exit(2);
            };
            st.c_sources.push(PathBuf::from(value));
        }
        "--auto-c-source" => {
            if st.auto_c_source {
                eprintln!("loi: '--auto-c-source' specified more than once");
                process::exit(2);
            }
            st.auto_c_source = true;
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_build_tool_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "--check" => {
            st.bind_check = true;
        }
        // `--strict` is accepted for `loi bind verify --strict`; verify is
        // always strict.
        "--strict" => {}

        "--feature" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--feature' requires a name");
                process::exit(2);
            };
            if value.is_empty() {
                eprintln!("loi: '--feature' requires a non-empty name");
                process::exit(2);
            }
            st.features.push(value.clone());
        }
        "--no-default-features" => {
            if st.no_default_features {
                eprintln!("loi: '--no-default-features' specified more than once");
                process::exit(2);
            }
            st.no_default_features = true;
        }
        "--timings" => {
            st.timings = true;
        }
        "--explain" => {
            st.explain = true;
        }
        "--graph" => {
            st.graph = true;
        }
        "--why" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--why' requires a module name");
                process::exit(2);
            };
            if st.why.replace(value.clone()).is_some() {
                eprintln!("loi: '--why' specified more than once");
                process::exit(2);
            }
        }
        "--unity" => {
            st.unity = true;
        }
        "--jobs" | "-j" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--jobs' requires a number");
                process::exit(2);
            };
            let parsed = value.parse::<usize>().unwrap_or(0);
            if parsed == 0 {
                eprintln!("loi: invalid --jobs value '{value}'");
                process::exit(2);
            }
            st.jobs = Some(parsed);
        }
        "--lib-dir" | "--stdlib-dir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--lib-dir' requires a path");
                process::exit(2);
            };
            let dir = PathBuf::from(value);
            if !dir.is_dir() {
                eprintln!("loi: '--lib-dir' is not a directory: {}", dir.display());
                process::exit(2);
            }
            st.lib_dirs.push(dir);
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_package_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "--path" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--path' requires a value");
                process::exit(2);
            };
            if st.add_path.replace(value.clone()).is_some() {
                eprintln!("loi: '--path' specified more than once");
                process::exit(2);
            }
        }
        "--git" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--git' requires a value");
                process::exit(2);
            };
            if st.add_git.replace(value.clone()).is_some() {
                eprintln!("loi: '--git' specified more than once");
                process::exit(2);
            }
        }
        "--branch" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--branch' requires a value");
                process::exit(2);
            };
            if st.add_branch.replace(value.clone()).is_some() {
                eprintln!("loi: '--branch' specified more than once");
                process::exit(2);
            }
        }
        "--tag" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--tag' requires a value");
                process::exit(2);
            };
            if st.add_tag.replace(value.clone()).is_some() {
                eprintln!("loi: '--tag' specified more than once");
                process::exit(2);
            }
        }
        "--rev" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--rev' requires a value");
                process::exit(2);
            };
            if st.add_rev.replace(value.clone()).is_some() {
                eprintln!("loi: '--rev' specified more than once");
                process::exit(2);
            }
        }
        "--subdir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--subdir' requires a value");
                process::exit(2);
            };
            if st.add_subdir.replace(value.clone()).is_some() {
                eprintln!("loi: '--subdir' specified more than once");
                process::exit(2);
            }
        }
        "--build" => {
            if st.add_build {
                eprintln!("loi: '--build' specified more than once");
                process::exit(2);
            }
            st.add_build = true;
        }
        "--packages" => {
            if st.clean_packages {
                eprintln!("loi: '--packages' specified more than once");
                process::exit(2);
            }
            st.clean_packages = true;
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_editor_options(
    st: &mut ParseState,
    args: &[String],
    index: &mut usize,
) -> bool {
    match args[*index].as_str() {
        "--line" | "--column" => {
            let flag = args[*index].clone();
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '{flag}' requires a positive integer");
                process::exit(2);
            };
            let Ok(parsed) = value.parse::<usize>() else {
                eprintln!("loi: '{flag}' requires a positive integer, got '{value}'");
                process::exit(2);
            };
            if parsed == 0 {
                eprintln!("loi: '{flag}' must be at least 1");
                process::exit(2);
            }
            let slot = if flag == "--line" {
                &mut st.line
            } else {
                &mut st.column
            };
            if slot.replace(parsed).is_some() {
                eprintln!("loi: '{flag}' specified more than once");
                process::exit(2);
            }
        }
        "--kind" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--kind' requires an LSP info kind");
                process::exit(2);
            };
            if value != "completion" && loi::InfoKind::parse(value).is_none() {
                eprintln!(
                    "loi: unknown info kind '{value}' (expected completion, hover, definition, signature, references, prepareRename, rename, documentSymbol, semanticTokens, inlayHint or foldingRange)"
                );
                process::exit(2);
            }
            if st.kind.replace(value.clone()).is_some() {
                eprintln!("loi: '--kind' specified more than once");
                process::exit(2);
            }
        }
        "--uri" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--uri' requires a document URI");
                process::exit(2);
            };
            if st.uri.replace(value.clone()).is_some() {
                eprintln!("loi: '--uri' specified more than once");
                process::exit(2);
            }
        }
        "--buffer" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--buffer' requires a path");
                process::exit(2);
            };
            if st.buffer.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: '--buffer' specified more than once");
                process::exit(2);
            }
        }
        "--new-name" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--new-name' requires a name");
                process::exit(2);
            };
            if st.new_name.replace(value.clone()).is_some() {
                eprintln!("loi: '--new-name' specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_color_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--error-format" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--error-format' requires 'human', 'short' or 'json'");
                process::exit(2);
            };
            let Some(parsed) = ErrorFormat::parse(value) else {
                eprintln!(
                    "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                );
                process::exit(2);
            };
            st.error_format = parsed;
        }
        value if value.starts_with("--error-format=") => {
            let value = &value["--error-format=".len()..];
            let Some(parsed) = ErrorFormat::parse(value) else {
                eprintln!(
                    "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                );
                process::exit(2);
            };
            st.error_format = parsed;
        }
        "--color" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--color' requires 'auto', 'always' or 'never'");
                process::exit(2);
            };
            let Some(parsed) = ColorChoice::parse(value) else {
                eprintln!(
                    "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                );
                process::exit(2);
            };
            st.color = parsed;
        }
        value if value.starts_with("--color=") => {
            let value = &value["--color=".len()..];
            let Some(parsed) = ColorChoice::parse(value) else {
                eprintln!(
                    "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                );
                process::exit(2);
            };
            st.color = parsed;
        }
        _ => return false,
    }
    true
}

pub(crate) fn parse_option(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    if parse_output_options(st, args, index) {
        return true;
    }
    if parse_profile_options(st, args, index) {
        return true;
    }
    if parse_profile_shorthand(st, args, index) {
        return true;
    }
    if parse_emit_options(st, args, index) {
        return true;
    }
    if parse_backend_options(st, args, index) {
        return true;
    }
    if parse_build_tool_options(st, args, index) {
        return true;
    }
    if parse_package_options(st, args, index) {
        return true;
    }
    if parse_editor_options(st, args, index) {
        return true;
    }
    if parse_color_options(st, args, index) {
        return true;
    }
    false
}
