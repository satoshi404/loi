use super::*;

pub(crate) const LLVM_PREDECLARED_EXTERNS: &[&str] = &["exit", "close", "malloc", "free"];

/// Symbols implemented by the LLVM backend for `stdlib/os/env.loi`.
pub(crate) fn loi_file_io_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare ptr @fopen(ptr, ptr)
declare i32 @fclose(ptr)
declare i32 @fseek(ptr, __SZ__, i32)
declare __SZ__ @ftell(ptr)
declare __SZ__ @fread(ptr, __SZ__, __SZ__, ptr)

@.loi_path_oom = internal constant [32 x i8] c"out of memory reading file path\00"
@.loi_file_open_fail = internal constant [20 x i8] c"could not open file\00"
@.loi_file_read_fail = internal constant [20 x i8] c"could not read file\00"
@.loi_file_rb = internal constant [3 x i8] c"rb\00"
@.loi_file_wb = internal constant [3 x i8] c"wb\00"

define ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column) {
entry:
  %len = extractvalue %LoiSlice %path, 1
  %size = add __SZ__ %len, 1
  %name = call ptr @malloc(__SZ__ %size)
  %failed = icmp eq ptr %name, null
  br i1 %failed, label %fail, label %copy

fail:
  %msg = getelementptr inbounds [32 x i8], ptr @.loi_path_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable

copy:
  %data = extractvalue %LoiSlice %path, 0
  %nonempty = icmp ne __SZ__ %len, 0
  br i1 %nonempty, label %do_copy, label %terminate

do_copy:
  call ptr @memcpy(ptr %name, ptr %data, __SZ__ %len)
  br label %terminate

terminate:
  %end = getelementptr inbounds i8, ptr %name, __SZ__ %len
  store i8 0, ptr %end
  ret ptr %name
}

define %LoiSlice @loi_read_file(%LoiSlice %path, i64 %line, i64 %column) {
entry:
  %name = call ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column)
  %mode = getelementptr inbounds [3 x i8], ptr @.loi_file_rb, __SZ__ 0, __SZ__ 0
  %file = call ptr @fopen(ptr %name, ptr %mode)
  call void @free(ptr %name)
  %open_failed = icmp eq ptr %file, null
  br i1 %open_failed, label %fail_open, label %seek_end

fail_open:
  %open_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_open_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %open_msg, i64 %line, i64 %column)
  unreachable

seek_end:
  %seeked = call i32 @fseek(ptr %file, __SZ__ 0, i32 2)
  %seek_failed = icmp ne i32 %seeked, 0
  br i1 %seek_failed, label %fail_read, label %tell

tell:
  %end = call __SZ__ @ftell(ptr %file)
  %invalid = icmp slt __SZ__ %end, 0
  br i1 %invalid, label %fail_read, label %rewind

rewind:
  %reset = call i32 @fseek(ptr %file, __SZ__ 0, i32 0)
  %reset_failed = icmp ne i32 %reset, 0
  br i1 %reset_failed, label %fail_read, label %allocate

allocate:
  %memory = call ptr @loi_alloc(__SZ__ %end, i64 %line, i64 %column)
  %with_data = insertvalue %LoiSlice undef, ptr %memory, 0
  %slice = insertvalue %LoiSlice %with_data, __SZ__ %end, 1
  %nonempty = icmp ne __SZ__ %end, 0
  br i1 %nonempty, label %read, label %close

read:
  %got = call __SZ__ @fread(ptr %memory, __SZ__ 1, __SZ__ %end, ptr %file)
  %short = icmp ne __SZ__ %got, %end
  br i1 %short, label %fail_read, label %close

close:
  %closed = call i32 @fclose(ptr %file)
  %close_failed = icmp ne i32 %closed, 0
  br i1 %close_failed, label %fail_after_close, label %done

done:
  ret %LoiSlice %slice

fail_after_close:
  %late_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_read_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %late_msg, i64 %line, i64 %column)
  unreachable

fail_read:
  %discard = call i32 @fclose(ptr %file)
  %read_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_read_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %read_msg, i64 %line, i64 %column)
  unreachable
}

define i1 @loi_write_file(%LoiSlice %path, %LoiSlice %data, i64 %line, i64 %column) {
entry:
  %result = alloca i1
  store i1 true, ptr %result
  %name = call ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column)
  %mode = getelementptr inbounds [3 x i8], ptr @.loi_file_wb, __SZ__ 0, __SZ__ 0
  %file = call ptr @fopen(ptr %name, ptr %mode)
  call void @free(ptr %name)
  %failed = icmp eq ptr %file, null
  br i1 %failed, label %no, label %write_check

write_check:
  %len = extractvalue %LoiSlice %data, 1
  %nonempty = icmp ne __SZ__ %len, 0
  br i1 %nonempty, label %write, label %close

write:
  %ptr = extractvalue %LoiSlice %data, 0
  %written = call __SZ__ @fwrite(ptr %ptr, __SZ__ 1, __SZ__ %len, ptr %file)
  %ok = icmp eq __SZ__ %written, %len
  store i1 %ok, ptr %result
  br label %close

close:
  %closed = call i32 @fclose(ptr %file)
  %close_failed = icmp ne i32 %closed, 0
  br i1 %close_failed, label %no, label %yes

yes:
  %final = load i1, ptr %result
  ret i1 %final

no:
  ret i1 false
}

@.loi_read_stdin_oom = internal constant [28 x i8] c"out of memory reading stdin\00"
@.loi_read_stdin_large = internal constant [25 x i8] c"stdin input is too large\00"
@.loi_read_stdin_error = internal constant [21 x i8] c"could not read stdin\00"

define %LoiSlice @loi_read_stdin(i64 %line, i64 %column) {
entry:
  %cap = alloca __SZ__
  %len = alloca __SZ__
  %buf = alloca ptr
  store __SZ__ 4096, ptr %cap
  store __SZ__ 0, ptr %len
  %initial = call ptr @malloc(__SZ__ 4096)
  %initial_failed = icmp eq ptr %initial, null
  br i1 %initial_failed, label %fail_oom, label %ready

ready:
  store ptr %initial, ptr %buf
  br label %read_loop

read_loop:
  %cur_len = load __SZ__, ptr %len
  %cur_cap = load __SZ__, ptr %cap
  %is_full = icmp eq __SZ__ %cur_len, %cur_cap
  br i1 %is_full, label %grow_check, label %read

grow_check:
  %too_large = icmp ugt __SZ__ %cur_cap, 9223372036854775807
  br i1 %too_large, label %fail_large, label %grow

grow:
  %new_cap = shl __SZ__ %cur_cap, 1
  %cur_buf = load ptr, ptr %buf
  %grown = call ptr @realloc(ptr %cur_buf, __SZ__ %new_cap)
  %realloc_failed = icmp eq ptr %grown, null
  br i1 %realloc_failed, label %fail_oom, label %grown_ok

grown_ok:
  store ptr %grown, ptr %buf
  store __SZ__ %new_cap, ptr %cap
  br label %read

read:
  %read_buf = load ptr, ptr %buf
  %read_len = load __SZ__, ptr %len
  %slot = getelementptr inbounds i8, ptr %read_buf, __SZ__ %read_len
  %cur_cap2 = load __SZ__, ptr %cap
  %remaining = sub __SZ__ %cur_cap2, %read_len
  %stream = call ptr @loi_stream(i32 0)
  %count = call __SZ__ @fread(ptr %slot, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %new_len = add __SZ__ %read_len, %count
  store __SZ__ %new_len, ptr %len
  %done = icmp eq __SZ__ %count, 0
  br i1 %done, label %finish, label %read_loop

finish:
  %finish_stream = call ptr @loi_stream(i32 0)
  %read_error = call i32 @ferror(ptr %finish_stream)
  %failed = icmp ne i32 %read_error, 0
  br i1 %failed, label %fail_error, label %copy

copy:
  %copy_len = load __SZ__, ptr %len
  %copy_buf = load ptr, ptr %buf
  %memory = call ptr @loi_alloc(__SZ__ %copy_len, i64 %line, i64 %column)
  %nonempty = icmp ne __SZ__ %copy_len, 0
  br i1 %nonempty, label %do_copy, label %release

do_copy:
  %copied = call ptr @memcpy(ptr %memory, ptr %copy_buf, __SZ__ %copy_len)
  br label %release

release:
  %old_buf = load ptr, ptr %buf
  call void @free(ptr %old_buf)
  %slice = insertvalue %LoiSlice undef, ptr %memory, 0
  %result = insertvalue %LoiSlice %slice, __SZ__ %copy_len, 1
  ret %LoiSlice %result

fail_large:
  %large_text = getelementptr inbounds [25 x i8], ptr @.loi_read_stdin_large, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %large_text, i64 %line, i64 %column)
  unreachable

fail_oom:
  %oom_text = getelementptr inbounds [28 x i8], ptr @.loi_read_stdin_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %oom_text, i64 %line, i64 %column)
  unreachable

fail_error:
  %error_text = getelementptr inbounds [21 x i8], ptr @.loi_read_stdin_error, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %error_text, i64 %line, i64 %column)
  unreachable
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "icmp ugt i32 %cur_cap, 9223372036854775807",
            "icmp ugt i32 %cur_cap, 2147483647",
        );
    }
    s
}

