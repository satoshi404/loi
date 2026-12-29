use super::*;

pub(crate) const LLVM_STDIO_HELPERS: &[&str] = &[
    "loi_stdio_read_exact",
    "loi_stdio_write_all",
    "loi_stdio_flush",
];

/// Byte-exact framed I/O on the C `FILE*` streams. The loop and error contract
/// mirror `stdlib/ffi_wrap.c`; LLVM calls libc directly instead of linking a
/// C translation unit, preserving ordering with `print` and `printf`.
pub(crate) fn loi_stdio_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare __SZ__ @fread(ptr, __SZ__, __SZ__, ptr)
declare i32 @fflush(ptr)

define __SZ__ @loi_stdio_read_exact(ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %empty = icmp eq __SZ__ %len, 0
  br i1 %empty, label %done, label %check_buffer

check_buffer:
  %missing = icmp eq ptr %buffer, null
  br i1 %missing, label %invalid, label %loop

invalid:
  ret __SZ__ -1

loop:
  %total = phi __SZ__ [ 0, %check_buffer ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %read

read:
  %dest = getelementptr i8, ptr %buffer, __SZ__ %total
  %stream = call ptr @loi_stream(i32 0)
  %got_bytes = call __SZ__ @fread(ptr %dest, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %stalled = icmp eq __SZ__ %got_bytes, 0
  br i1 %stalled, label %eof, label %got

eof:
  %error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %error, 0
  br i1 %failed, label %invalid, label %done

got:
  %next = add __SZ__ %total, %got_bytes
  br label %loop

done:
  %result = phi __SZ__ [ 0, %entry ], [ %total, %loop ], [ %total, %eof ]
  ret __SZ__ %result
}

define __SZ__ @loi_stdio_write_all(%LoiSlice %data) {
entry:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret __SZ__ -1

loop:
  %total = phi __SZ__ [ 0, %entry ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %write

write:
  %source = getelementptr i8, ptr %buffer, __SZ__ %total
  %stream = call ptr @loi_stream(i32 1)
  %put_bytes = call __SZ__ @fwrite(ptr %source, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %stalled = icmp eq __SZ__ %put_bytes, 0
  br i1 %stalled, label %eof, label %got

eof:
  %error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %error, 0
  br i1 %failed, label %invalid, label %done

got:
  %next = add __SZ__ %total, %put_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %eof ]
  ret __SZ__ %result
}

define void @loi_stdio_flush() {
entry:
  %stream = call ptr @loi_stream(i32 1)
  %result = call i32 @fflush(ptr %stream)
  ret void
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

