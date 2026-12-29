use super::*;

pub(crate) const LLVM_NET_HELPERS: &[&str] = &["loi_net_tcp_connect", "loi_net_send", "loi_net_recv"];

pub(crate) fn loi_read_line_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare i32 @getchar()

@.loi_read_line_oom = internal constant [28 x i8] c"out of memory reading stdin\00"
@.loi_read_line_large = internal constant [25 x i8] c"stdin input is too large\00"
@.loi_read_line_error = internal constant [21 x i8] c"could not read stdin\00"

define %LoiSlice @loi_read_line(i64 %line, i64 %column) {
entry:
  %cap = alloca __SZ__
  %len = alloca __SZ__
  %buf = alloca ptr
  store __SZ__ 128, ptr %cap
  store __SZ__ 0, ptr %len
  %initial = call ptr @malloc(__SZ__ 128)
  %initial_failed = icmp eq ptr %initial, null
  br i1 %initial_failed, label %fail_oom, label %ready

ready:
  store ptr %initial, ptr %buf
  br label %read_loop

read_loop:
  %ch = call i32 @getchar()
  %at_eof = icmp eq i32 %ch, -1
  br i1 %at_eof, label %finish, label %newline_check

newline_check:
  %is_newline = icmp eq i32 %ch, 10
  br i1 %is_newline, label %finish, label %capacity_check

capacity_check:
  %cur_len = load __SZ__, ptr %len
  %cur_cap = load __SZ__, ptr %cap
  %is_full = icmp eq __SZ__ %cur_len, %cur_cap
  br i1 %is_full, label %grow_check, label %append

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
  br label %append

append:
  %append_buf = load ptr, ptr %buf
  %append_len = load __SZ__, ptr %len
  %slot = getelementptr inbounds i8, ptr %append_buf, __SZ__ %append_len
  %byte = trunc i32 %ch to i8
  store i8 %byte, ptr %slot
  %next_len = add __SZ__ %append_len, 1
  store __SZ__ %next_len, ptr %len
  br label %read_loop

finish:
  %stream = call ptr @loi_stream(i32 0)
  %read_error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %read_error, 0
  br i1 %failed, label %fail_error, label %strip_cr

strip_cr:
  %final_len = load __SZ__, ptr %len
  %empty = icmp eq __SZ__ %final_len, 0
  br i1 %empty, label %copy, label %last_byte

last_byte:
  %final_buf = load ptr, ptr %buf
  %last_index = sub __SZ__ %final_len, 1
  %last_ptr = getelementptr inbounds i8, ptr %final_buf, __SZ__ %last_index
  %last = load i8, ptr %last_ptr
  %is_cr = icmp eq i8 %last, 13
  br i1 %is_cr, label %shorten, label %copy

shorten:
  %shorter = sub __SZ__ %final_len, 1
  store __SZ__ %shorter, ptr %len
  br label %copy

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
  %large_text = getelementptr inbounds [25 x i8], ptr @.loi_read_line_large, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %large_text, i64 %line, i64 %column)
  unreachable

fail_oom:
  %oom_text = getelementptr inbounds [28 x i8], ptr @.loi_read_line_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %oom_text, i64 %line, i64 %column)
  unreachable

fail_error:
  %error_text = getelementptr inbounds [21 x i8], ptr @.loi_read_line_error, __SZ__ 0, __SZ__ 0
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

