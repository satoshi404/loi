//! Compiling generated C and libraries, temporary paths.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_c(
    compiler: &Tool,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    output: &Path,
    c_path: &Path,
    c_sources: &[PathBuf],
    object_only: bool,
    link_inputs: &[String],
    link_context: Option<&LinkContext>,
) -> bool {
    if object_only && !c_sources.is_empty() {
        eprintln!("loi: '--c-source' cannot be combined with '--emit obj'");
        return false;
    }
    let mut command = compiler.command();
    command.arg("-std=c11");
    if let Some(profile) = profile {
        command.arg(profile.cc_flag());
        if matches!(profile, BuildProfile::Debug) {
            command.arg("-g");
        }
    }
    if let Some(flag) = arena_flag {
        command.arg(flag);
    }
    if object_only {
        for flag in cc_flags {
            command.arg(flag);
        }
        command.arg("-c");
    }
    command.arg("-o").arg(output).arg(c_path);
    if !object_only {
        for source in c_sources {
            command.arg(source);
        }
        // Linker inputs (notably `-l` flags) must follow the objects that
        // reference them, so forward extra compiler flags here.
        for flag in cc_flags {
            command.arg(flag);
        }
        // Package metadata contributes `-L`, `-l`, explicit archives and
        // extra link flags. They follow the objects for static linking.
        for input in link_inputs {
            command.arg(input);
        }
        // Link with the math library so intrinsics such as `sqrt` resolve.
        command.arg("-lm");
    }
    match link_context {
        Some(context) if !object_only => run_c_link(compiler, &mut command, context),
        _ => run_tool(compiler, "C compiler", &mut command),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_library(
    compiler: &Tool,
    archiver: &Tool,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    output: &Path,
    c_path: &Path,
    c_sources: &[PathBuf],
) -> bool {
    let object = temporary_object_path();
    let compiled = compile_c(
        compiler,
        profile,
        cc_flags,
        arena_flag,
        &object,
        c_path,
        &[],
        true,
        &[],
        None,
    );
    let mut extra_objects = Vec::new();
    let mut extras_ok = true;
    if compiled {
        for source in c_sources {
            let extra = temporary_object_path();
            let ok = compile_c(
                compiler,
                profile,
                cc_flags,
                arena_flag,
                &extra,
                source,
                &[],
                true,
                &[],
                None,
            );
            if ok {
                extra_objects.push(extra);
            } else {
                extras_ok = false;
                break;
            }
        }
    }
    let archived = if compiled && extras_ok {
        let mut command = archiver.command();
        command
            .arg("rcs")
            .arg(output)
            .arg(&object)
            .args(&extra_objects);
        run_tool(archiver, "archiver", &mut command)
    } else {
        false
    };
    let _ = fs::remove_file(&object);
    for extra in extra_objects {
        let _ = fs::remove_file(extra);
    }
    compiled && extras_ok && archived
}

pub(crate) fn temporary_object_path() -> PathBuf {
    temporary_path("o")
}
pub(crate) fn temporary_c_path() -> PathBuf {
    temporary_path("c")
}

pub(crate) fn temporary_path(extension: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    env::temp_dir().join(format!("loi-build-{}-{nanos}.{extension}", process::id()))
}
