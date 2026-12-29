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
    let mut s = String::from(
        r#"
declare i32 @open(ptr, i32, ...)
declare i32 @access(ptr, i32)
declare __SZ__ @read(i32, ptr, __SZ__)
declare __SZ__ @write(i32, ptr, __SZ__)

define i32 @loi_io_open(ptr %path, i32 %write) {
entry:
  %missing = icmp eq ptr %path, null
  br i1 %missing, label %invalid, label %flags

flags:
  %writing = icmp ne i32 %write, 0
  %read_flags = select i1 %writing, i32 577, i32 0
  %fd = call i32 (ptr, i32, ...) @open(ptr %path, i32 %read_flags, i32 420)
  %failed = icmp slt i32 %fd, 0
  br i1 %failed, label %invalid, label %ok

invalid:
  ret i32 -1

ok:
  ret i32 %fd
}

define i1 @loi_os_path_exists(%LoiSlice %path) {
entry:
  %len = extractvalue %LoiSlice %path, 1
  %data = extractvalue %LoiSlice %path, 0
  %empty = icmp eq __SZ__ %len, 0
  br i1 %empty, label %absent, label %check_data

check_data:
  %missing = icmp eq ptr %data, null
  br i1 %missing, label %absent, label %copy

copy:
  %size = add __SZ__ %len, 1
  %buffer = call ptr @malloc(__SZ__ %size)
  %alloc_failed = icmp eq ptr %buffer, null
  br i1 %alloc_failed, label %absent, label %memcpy

memcpy:
  %copied = call ptr @memcpy(ptr %buffer, ptr %data, __SZ__ %len)
  %end = getelementptr i8, ptr %buffer, __SZ__ %len
  store i8 0, ptr %end
  %status = call i32 @access(ptr %buffer, i32 0)
  call void @free(ptr %buffer)
  %found = icmp eq i32 %status, 0
  br i1 %found, label %present, label %absent

present:
  ret i1 true

absent:
  ret i1 false
}

define i64 @loi_io_read(i32 %fd, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret i64 -1

loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %read

read:
  %dest = getelementptr i8, ptr %buffer, __SZ__ %total
  %got_bytes = call __SZ__ @read(i32 %fd, ptr %dest, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %got_bytes, 1
  br i1 %stalled, label %check_error, label %got

check_error:
  %negative = icmp slt __SZ__ %got_bytes, 0
  br i1 %negative, label %invalid, label %done

got:
  %next = add __SZ__ %total, %got_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error ]
__IO_READ_DONE_RETURN__
}

define i64 @loi_io_write(i32 %fd, %LoiSlice %data) {
entry:
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret i64 -1

loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %write

write:
  %source = getelementptr i8, ptr %buffer, __SZ__ %total
  %put_bytes = call __SZ__ @write(i32 %fd, ptr %source, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %put_bytes, 1
  br i1 %stalled, label %check_error_write, label %got

check_error_write:
  %negative = icmp slt __SZ__ %put_bytes, 0
  br i1 %negative, label %invalid, label %done

got:
  %next = add __SZ__ %total, %put_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error_write ]
__IO_WRITE_DONE_RETURN__
}
"#,
    );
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

