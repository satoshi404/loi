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
    let mut s = String::from(
        r#"
define i1 @loi_os_has_env(ptr %name) {
entry:
  %missing_name = icmp eq ptr %name, null
  br i1 %missing_name, label %absent, label %lookup

lookup:
  %value = call ptr @getenv(ptr %name)
  %found = icmp ne ptr %value, null
  ret i1 %found

absent:
  ret i1 false
}

define i32 @loi_os_env_i32(ptr %name, i32 %fallback) {
entry:
  %missing_name = icmp eq ptr %name, null
  br i1 %missing_name, label %fallback_block, label %lookup

lookup:
  %text = call ptr @getenv(ptr %name)
  %missing = icmp eq ptr %text, null
  br i1 %missing, label %fallback_block, label %first_byte

first_byte:
  %first = load i8, ptr %text
  %empty = icmp eq i8 %first, 0
  br i1 %empty, label %fallback_block, label %convert

convert:
  %end = alloca ptr
  %raw = call __LG__ @strtol(ptr %text, ptr %end, i32 10)
  %value = __STRTOL_EXTEND__
  %endptr = load ptr, ptr %end
  %no_digits = icmp eq ptr %endptr, %text
  %terminator = load i8, ptr %endptr
  %trailing = icmp ne i8 %terminator, 0
  %too_small = icmp slt __SZ__ %value, -2147483648
  %too_large = icmp sgt __SZ__ %value, 2147483647
  %invalid_end = or i1 %no_digits, %trailing
  %invalid_low = or i1 %invalid_end, %too_small
  %invalid = or i1 %invalid_low, %too_large
  br i1 %invalid, label %fallback_block, label %ok

fallback_block:
  ret i32 %fallback

ok:
  %result = trunc __SZ__ %value to i32
  ret i32 %result
}

define i64 @loi_os_getenv(%LoiSlice %name, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %name_len = extractvalue %LoiSlice %name, 1
  %name_data = extractvalue %LoiSlice %name, 0
  %data_len = extractvalue %LoiSlice %data, 1
  %data_data = extractvalue %LoiSlice %data, 0
  %name_nonempty = icmp ne __SZ__ %name_len, 0
  %name_missing = icmp eq ptr %name_data, null
  %bad_name = and i1 %name_nonempty, %name_missing
  br i1 %bad_name, label %invalid, label %allocate

allocate:
  %key_size = add __SZ__ %name_len, 1
  %key = call ptr @malloc(__SZ__ %key_size)
  %alloc_failed = icmp eq ptr %key, null
  br i1 %alloc_failed, label %invalid, label %copy_key

copy_key:
  %nonempty = icmp ne __SZ__ %name_len, 0
  br i1 %nonempty, label %copy_bytes, label %terminate

copy_bytes:
  %copied = call ptr @memcpy(ptr %key, ptr %name_data, __SZ__ %name_len)
  br label %terminate

terminate:
  %end = getelementptr i8, ptr %key, __SZ__ %name_len
  store i8 0, ptr %end
  %value = call ptr @getenv(ptr %key)
  call void @free(ptr %key)
  %missing = icmp eq ptr %value, null
  br i1 %missing, label %invalid, label %length

length:
  %full = call __SZ__ @strlen(ptr %value)
  %fits = icmp ult __SZ__ %full, %data_len
  %count = select i1 %fits, __SZ__ %full, __SZ__ %data_len
  %has_bytes = icmp ne __SZ__ %count, 0
  br i1 %has_bytes, label %check_data, label %done

check_data:
  %null_data = icmp eq ptr %data_data, null
  br i1 %null_data, label %invalid, label %copy_value

copy_value:
  %written = call ptr @memcpy(ptr %data_data, ptr %value, __SZ__ %count)
  br label %done

done:
__ENV_DONE_RETURN__

invalid:
  ret i64 -1
}

__ERRNO_DEFINITION__
"#,
    );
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

