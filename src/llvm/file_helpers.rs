use super::*;
pub(crate) const LLVM_FILE_HELPERS: &[&str] = &[
    "loi_io_open",
    "loi_os_path_exists",
    "loi_io_read",
    "loi_io_write",
];
/// POSIX/Windows file helpers mirroring `stdlib/ffi_wrap.c`. Paths arrive as
/// Loi slices and are copied into NUL-terminated buffers before entering libc.
pub(crate) fn loi_file_helpers(sz: &str, lg: &str, windows: bool) -> String {
    let mut s = String::from(include_str!("runtime/file_helpers.ll"));
    s = s.replace("__SZ__", sz).replace("__LG__", lg);
    if windows {
        // UCRT spells the POSIX names with a leading underscore, uses Windows
        // `_O_*` flags and returns `int` (32-bit `long` is not used here).
        s = s
            .replace("declare i32 @open(ptr, i32, ...)", "declare i32 @_open(ptr, i32, i32)")
            .replace("declare i32 @access(ptr, i32)", "declare i32 @_access(ptr, i32)")
            .replace(
                &format!("declare {sz} @read(i32, ptr, {sz})"),
                "declare i32 @_read(i32, ptr, i32)",
            )
            .replace(
                &format!("declare {sz} @write(i32, ptr, {sz})"),
                "declare i32 @_write(i32, ptr, i32)",
            )
            .replace(
                "select i1 %writing, i32 577, i32 0",
                "select i1 %writing, i32 33537, i32 32768",
            )
            .replace(
                "@open(ptr %path, i32 %read_flags, i32 420)",
                "@_open(ptr %path, i32 %read_flags, i32 384)",
            )
            .replace("@access(ptr %buffer, i32 0)", "@_access(ptr %buffer, i32 0)")
            .replace(
                &format!("  %got_bytes = call {sz} @read(i32 %fd, ptr %dest, {sz} %remaining)"),
                &format!(
                    "  %remaining32 = trunc {sz} %remaining to i32\n  %raw_got = call i32 @_read(i32 %fd, ptr %dest, i32 %remaining32)\n  %got_bytes = sext i32 %raw_got to {sz}"
                ),
            )
            .replace(
                &format!("  %put_bytes = call {sz} @write(i32 %fd, ptr %source, {sz} %remaining)"),
                &format!(
                    "  %remaining32 = trunc {sz} %remaining to i32\n  %raw_put = call i32 @_write(i32 %fd, ptr %source, i32 %remaining32)\n  %put_bytes = sext i32 %raw_put to {sz}"
                ),
            );
    }
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__ENV_DONE_RETURN__",
            "  %full64 = zext i32 %full to i64\n  ret i64 %full64",
        );
        s = s.replace(
            "__IO_READ_DONE_RETURN__",
            "  %result64 = zext i32 %result to i64\n  ret i64 %result64",
        );
        s = s.replace(
            "__IO_WRITE_DONE_RETURN__",
            "  %result64 = zext i32 %result to i64\n  ret i64 %result64",
        );
    } else {
        s = s.replace("__ENV_DONE_RETURN__", "  ret i64 %full");
        s = s.replace("__IO_READ_DONE_RETURN__", "  ret i64 %result");
        s = s.replace("__IO_WRITE_DONE_RETURN__", "  ret i64 %result");
    }
    s
}
