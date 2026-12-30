use super::*;
pub(crate) const LLVM_ENV_HELPERS: &[&str] = &[
    "loi_os_has_env",
    "loi_os_env_i32",
    "loi_os_getenv",
    "loi_os_errno",
];
/// Environment access that mirrors `stdlib/ffi_wrap.c`. `loi_os_pid` and
/// `loi_os_exit` already bind to libc directly and need no local helper.
pub(crate) fn loi_env_helpers(sz: &str, lg: &str, windows: bool) -> String {
    let mut s = String::from(include_str!("runtime/env_helpers.ll"));
    let errno_definition = if windows {
        "declare ptr @_errno()\n\
         define i32 @loi_os_errno() {\n\
         entry:\n\
           %location = call ptr @_errno()\n\
           %value = load i32, ptr %location\n\
           ret i32 %value\n\
         }\n"
    } else {
        "declare extern_weak ptr @__errno_location()\n\
         declare extern_weak ptr @__errno()\n\
         define i32 @loi_os_errno() {\n\
         entry:\n\
           %glibc = icmp ne ptr @__errno_location, null\n\
           br i1 %glibc, label %glibc_call, label %bionic_call\n\
         glibc_call:\n\
           %location = call ptr @__errno_location()\n\
           %value = load i32, ptr %location\n\
           ret i32 %value\n\
         bionic_call:\n\
           %bionic_location = call ptr @__errno()\n\
           %bionic_value = load i32, ptr %bionic_location\n\
           ret i32 %bionic_value\n\
         }\n"
    };
    let strtol_extend = if sz == lg {
        format!("add {sz} %raw, 0")
    } else {
        format!("sext {lg} %raw to {sz}")
    };
    s = s
        .replace("__ERRNO_DEFINITION__", errno_definition)
        .replace("__STRTOL_EXTEND__", &strtol_extend)
        .replace("__SZ__", sz)
        .replace("__LG__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__ENV_DONE_RETURN__",
            "  %full64 = zext i32 %full to i64\n  ret i64 %full64",
        );
    } else {
        s = s.replace("__ENV_DONE_RETURN__", "  ret i64 %full");
    }
    s
}
